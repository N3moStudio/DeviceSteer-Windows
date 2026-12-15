# Contributing

Start from a topic branch. Keep changes to the native window, device protocol and media adapter reviewable separately. Include a failing or previously missing test for a bug fix.

- Run the [checks](BUILDING.md) relevant to your change. For Windows-only code, check both CPU architectures. Note which tests used real hardware.
- UI text comes from app/src/locales. Keep keys and placeholders consistent across the catalogs.
- Use synthetic inputs or a blank Calculator screen. Never include pairing records, device identifiers, recordings, account names, clipboard contents or raw diagnostic traces.
- For an issue, describe the expected behavior, the steps that reproduce the problem, Windows architecture, iOS version, connection type and selected decoder. Use [the security guidance](SECURITY.md) for sensitive reports.
- For context on device behavior, see the [upstream engineering notes](https://github.com/sunghyun-k/devicesteer/blob/5faf52bcc319f999dbe7baa90d6944480d476c94/docs/PITFALLS.md). Numbered comments in the source refer to that document.
