# Security policy

Use this emulator only with trusted clients, SQL and data. It is a local development tool. Listeners use plaintext and accept anonymous requests by default. `BQ_EMULATOR_TOKEN` adds a shared bearer token. TLS, OAuth and IAM are not enforced. SQL and local storage access run with the server's privileges. Do not expose it to untrusted networks or use production credentials or sensitive data.

Report suspected vulnerabilities privately through the repository's [security advisories](https://github.com/guywaldman/bigquery-emulator/security/advisories) using “Report a vulnerability” if available. If private reporting is unavailable, open an issue asking for a private contact **without including vulnerability details**. Include affected versions, impact and reproduction steps only in the private report. Please allow time for investigation and coordinated disclosure.
