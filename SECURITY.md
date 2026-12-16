# Security

The client parses files from untrusted sources (tracks and replays from the internet, TMX downloads, `tmtp://`
links). Crashes or hangs on malformed files, path traversal when saving downloads, or code execution are security
issues.

**Please do not open a public issue for these.** Report them privately through GitHub's
"Report a vulnerability" button on the Security tab of this repository. Include the file or link that triggers the
problem and the version or commit you tested.

We will confirm receipt within a week and publish a fix and an advisory once it is resolved.

Out of scope: cheating in offline play, and anything that needs the original game's online services (this client
does not connect to them).
