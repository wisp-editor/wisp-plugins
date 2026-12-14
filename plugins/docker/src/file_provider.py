"""Runs inside the selected Linux container. One JSON request on stdin."""

import fcntl
import hashlib
import json
import os
import stat
import sys
import uuid

MAX = 65536
DIRECTORY = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY


def component(name):
    if not name or name in (".", "..") or "/" in name or not name.isprintable():
        raise ValueError
    return name


def snapshot(name, limit):
    before = os.lstat(name)
    if not stat.S_ISREG(before.st_mode) or before.st_size > limit:
        raise ValueError
    fd = os.open(name, os.O_NOFOLLOW | os.O_RDONLY | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or not os.path.samestat(before, info):
            raise ValueError
        data = stream.read(limit + 1)
        if len(data) > limit or b"\0" in data or info.st_size != len(data):
            raise ValueError
        text = data.decode("utf-8")
        digest = hashlib.sha256(data).hexdigest()
        revision = f"{info.st_dev}-{info.st_ino}-{info.st_ctime_ns}-{digest}"
        return info, revision, text


def perform(request):
    action, path, revision, value, limit = request
    if not path.startswith("/") or not 0 <= limit <= MAX:
        raise ValueError
    parts = path[1:].split("/") if path != "/" else []
    name = None if action == "list" else component(parts.pop())
    os.chdir("/")
    for part in parts:
        fd = os.open(component(part), DIRECTORY)
        try:
            os.fchdir(fd)
        finally:
            os.close(fd)
    if action == "list":
        entries = []
        with os.scandir() as listing:
            for index, entry in enumerate(listing):
                if index >= min(512, limit):
                    raise ValueError
                if not entry.name.isprintable():
                    continue
                folder = entry.is_dir(follow_symlinks=False)
                if folder or entry.is_file(follow_symlinks=False):
                    entries.append([entry.name, folder, entry.stat(follow_symlinks=False).st_size])
        return sorted(entries)

    # Serialize cooperating writers across inode replacement. A busy
    # directory fails immediately so a disconnected caller cannot queue writes.
    lock = os.open(".", DIRECTORY)
    try:
        if action not in ("read", "stat"):
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        info, current, text = snapshot(name, limit)
        if action in ("stat", "read"):
            return [current, info.st_size, text if action == "read" else ""]
        if revision != current:
            return None
        if action == "delete":
            os.unlink(name)
        elif action == "rename":
            # A destination that already exists must never be overwritten.
            os.link(name, component(value), follow_symlinks=False)
            os.unlink(name)
        elif action == "save":
            data = value.encode("utf-8")
            if (len(data) > limit or b"\0" in data or info.st_nlink != 1
                    or info.st_mode & 0o7000 or os.listxattr(name, follow_symlinks=False)):
                raise ValueError
            temp = ".wisp-" + uuid.uuid4().hex
            fd = os.open(temp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
            try:
                with os.fdopen(fd, "wb") as stream:
                    stream.write(data)
                    stream.flush()
                    os.fchown(fd, info.st_uid, info.st_gid)
                    os.fchmod(fd, stat.S_IMODE(info.st_mode))
                    os.fsync(fd)
                if snapshot(name, limit)[1] != current:
                    return None
                os.replace(temp, name)
                temp = None
                _, committed, content = snapshot(name, limit)
                if content != value:
                    return None
                return committed
            finally:
                if temp is not None:
                    os.unlink(temp)
        else:
            raise ValueError
        return True
    finally:
        os.close(lock)


if __name__ == "__main__":
    try:
        print(json.dumps(perform(json.load(sys.stdin))))
    except (OSError, ValueError, IndexError):
        sys.exit(1)
