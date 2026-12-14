# JavaScript Packages

Install JavaScript Projects and JavaScript Packages, trust the folder
and approve their capabilities. Have the relevant manager on PATH.
Choose a package by its relative directory. The project service checks
the packageManager declaration, workspace membership and lockfiles. If
there is no manager evidence, the plugin uses npm. Conflicting markers
stop the command.

- **Run Package Script** shows each script and its body. Selecting a
  script runs it in its package directory. Scripts execute project code
  and can change files. See Show Log on the plugin for output.
- **Stop Package Command** ends the current process group. One command
  runs at a time. An interrupted install may leave partial changes.
- **Inspect Package Dependencies** lists declared ranges by section.
  This reads package.json without contacting a registry.
- **Preview Adding a Package Dependency** accepts an exact registry
  version such as kleur@4.1.5 or @scope/name@1.2.3.
- **Preview Removing a Package Dependency** offers existing declarations.
  Review the change, directory, command, manifest and expected lockfile.
  Only **Apply** launches a package manager. Cancel leaves the project
  untouched. Reselect after a package, workspace or lockfile change.

The preview describes direct changes. The package manager determines
transitive dependencies and can download packages, change installation
files or run lifecycle scripts. Manager-specific workspace root policies
still apply. npm uses an explicit prefix and workspace member. pnpm
uses the reviewed lock directory and rejects custom lockfile layouts.
For changes with Bun or Yarn Classic the manager must also confirm the
workspace boundary. A different or unsupported answer stops the change.
Limits are 16,384 manifest matches before filtering, 1,024 packages,
1 MiB per manifest or configuration and 16 MiB per lockfile.
