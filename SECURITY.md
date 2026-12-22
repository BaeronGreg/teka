# Security policy

## Supported versions
Only the [latest release](https://github.com/BaeronGreg/teka/releases/latest) gets security fixes. Please check that the problem is still there before reporting it.

## Reporting a vulnerability
Please do not open a public issue for a vulnerability.

Use GitHub's private form: [Report a vulnerability](https://github.com/BaeronGreg/teka/security/advisories/new). Only the maintainers can see the report.

Please include:
- the Teka version and the Windows version;
- what an attacker could do;
- the steps or a sample file that show the problem.

Teka is maintained by volunteers in their free time, so we cannot promise a fixed response time. We will reply in the report, and once a fix is released we will publish the details and credit you if you wish.

## What is especially important
- **Updates** — downloading and replacing the program file.
- **Administrator rights** — the installer and actions run through UAC.
- **Servers and cloud storage** — FTP, SFTP, WebDAV, sign-in and stored access keys.
- **Files from others** — archives, images and documents that Teka opens or previews.
- **Communication between Teka processes** — the local pipe.
- **Assistants and other programs** — commands and the MCP server: doing without permission what the user has not allowed, getting around the question before a change of files, or reaching the places closed to assistants.

## Good to know
- Release files are not digitally signed yet, so Windows SmartScreen may show a warning. That alone is not a vulnerability. Download Teka only from this repository's releases.
- Scripts and custom buttons run with the user's rights by design. A way to run them without the user's action is a vulnerability.
- What Teka sends over the network is described in [PRIVACY.md](PRIVACY.md).
