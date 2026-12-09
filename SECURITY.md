# Security policy

CFUC runs with administrator rights, talks to a kernel driver and can stop other programs. Security reports are taken seriously.

## Supported versions

Only the latest release receives fixes. Please update before reporting.

## Reporting a vulnerability

**Please do not open a public issue for a security problem.** Use GitHub's private reporting instead:

1. Open the repository's **Security** tab.
2. Click **Report a vulnerability**.
3. Describe what you found, how to reproduce it and what an attacker could achieve.

CFUC is maintained by one volunteer, so replies are best-effort: expect an acknowledgement within about a week and a fix or a decision as soon as practical. You will be credited in the release notes unless you prefer not to be.

## What is in scope

- Code in this repository: the application, the installer script, the build scripts.
- Ways a local user without administrator rights could make CFUC do something privileged (for example through the settings file, the single-instance events or the startup task).
- Ways CFUC could be tricked into stopping or starting processes or services outside its built-in list of known fan and lighting programs.
- The installer: unsafe file locations, permissions or uninstall behaviour.

## What is out of scope

- The **PawnIO** driver itself and the PawnIO modules: report those upstream at <https://github.com/namazso/PawnIO> and <https://github.com/namazso/PawnIO.Modules>.
- Vulnerabilities in Windows, graphics drivers or other vendors' software.
- Anything that needs an attacker who already has administrator rights.

## Notes for users

- Download CFUC only from this repository's **Releases** page. Each release lists the SHA-256 checksum of the installer; compare it with `Get-FileHash CFUC-Setup-*.exe`.
- The installer and executable are **not code-signed** at this time, so Windows SmartScreen may warn about an unknown publisher.
