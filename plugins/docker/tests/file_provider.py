"""Exercise the embedded helper on Linux, only under a temporary directory."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def request(op, path, rev="", value="", ok=True):
    body = json.dumps([op, str(path), rev, value, 512 if op == "list" else 65536])
    result = subprocess.run([sys.executable, "-I", "-S", "-c", helper],
                            input=body, capture_output=True, text=True, timeout=5)
    assert (result.returncode == 0) == ok, (op, result)
    if ok:
        return json.loads(result.stdout)


if __name__ == "__main__":
    helper = (Path(__file__).resolve().parents[1] / "src/file_provider.py").read_text() if "__file__" in globals() and __file__ != "<stdin>" else os.environ["HELPER"]
    with tempfile.TemporaryDirectory() as root:
        directory = Path(root)
        path = directory / "sample.txt"
        path.write_text("sample")
        assert request("list", directory) == [["sample.txt", False, 6]]
        rev, _, text = request("read", path)
        assert text == "sample" and request("stat", path)[0] == rev
        next_rev = request("save", path, rev, "after")
        assert request("read", path) == [next_rev, 5, "after"]
        path.write_text("external")
        for action in ("save", "rename", "delete"):
            assert request(action, path, next_rev, "other") is None
            assert path.read_text() == "external"
        link = directory / "link"
        link.symlink_to(path)
        request("read", link, ok=False)
        request("read", directory / "../sample.txt", ok=False)
        rev = request("stat", path)[0]
        request("rename", path, rev, "link", ok=False)
        request("rename", path, rev, "../escape", ok=False)
        assert request("rename", path, rev, "moved")
        moved = directory / "moved"
        assert request("delete", moved, request("stat", moved)[0])
        assert not moved.exists() and not path.exists()
        path.write_bytes(b"x" * 65537)
        request("read", path, ok=False)
        print("PASS browse, edit, conflict, link, rename, delete and size limit")
