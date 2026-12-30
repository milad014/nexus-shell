# Security policy

NEXUS is early-stage software and has not undergone an independent security audit.

## Reporting a vulnerability

Please do not publish credentials, personal data, or a working exploit in a public issue. Use GitHub's private vulnerability reporting feature if enabled for this repository. Otherwise contact the maintainers privately through their GitHub profile.

Include:
- Affected version or commit.
- Linux distribution and relevant environment details.
- Reproduction steps with secrets and personal data removed.
- Potential impact.

## Scope

Security-sensitive areas include shell event capture, local database permissions, Unix socket access control, model installation and checksum verification, and future agent execution boundaries.

## Supported versions

Security fixes are currently targeted at the latest main-branch version. There is no formal release-support policy yet.
