# Security policy

Tray Remote Control runs `ssh` and `kubectl` on your behalf and reads answers from machines and
clusters. Problems that let a machine, a cluster, a container or a settings file make the program
run something unintended, write outside the chosen folder, leak keys or tokens, or bypass a
confirmation are security problems.

## Reporting

Report privately through GitHub: the repository's **Security** tab → **Report a vulnerability**.
Do not open a public issue for a security problem.

Please include the version, the system, the steps to reproduce, and what an attacker controls
(the settings file, a machine's answers, a container, a cluster's API answers).

The report stays private until a fix is released. Fixes are mentioned in the `Security` section of
[CHANGELOG.md](CHANGELOG.md).

## Supported versions

Only the latest release receives fixes.

## Design notes

- The program listens on no port. Tunnels and SOCKS proxies bind to `127.0.0.1` only.
- Nothing is installed on machines or in clusters.
- Values from the settings, machines and clusters are validated before they reach a command line
  or a local path; remote scripts are constants and take their data on stdin.
- The kubeconfig is only read; kubectl is a pinned release checked by SHA-256 when the release is
  built.
- `sudo` passwords are typed into a terminal window and never seen by the program.
