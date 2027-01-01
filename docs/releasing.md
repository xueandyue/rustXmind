# Release checklist

## First public import

1. Review the icon provenance, contributions, bundled license notices and reference-only entries. Verify upstream copyright notices before distributing binaries.
2. Use the reviewed source snapshot in a new directory for a fresh public history. Check the Git author name and use a GitHub no-reply email. Keep the existing repository private if it contains personal metadata.
3. After choosing the GitHub owner, set repository and homepage in Cargo.toml, enable private vulnerability reports and verify links. Enable Actions and review the first Windows and macOS runs.

## Versioned releases

- Update Cargo.toml, Cargo.lock, both READMEs and the changelog. Confirm the [testing checklist](testing.md) and the required Source checks jobs, including the dependency audit.
- Review [the source allowlist](../scripts/source-files.txt) whenever adding or renaming files. Only list reviewed public files, one repository-relative path per line. Do not populate it by scanning directories. The local Windows package adds only the named executable, installer and checksum to this list.
- Public maps, the Markdown example and screenshots are pinned in [public-assets.sha256](../scripts/public-assets.sha256). After intentional changes, inspect the full map archive including attachments and notes, or inspect the screenshot for private paths. Only then update the reviewed entry with its SHA-256 and two spaces before its path. Never regenerate the checksums as part of packaging. A local change stops packaging before the output is opened.
- Run `python tests/release.py` with PowerShell 7 available. The desktop workflow also exercises portable installation, upgrade, removal and notice links in the built artifacts. The draft waits for the reusable quality workflow and both platforms.
- Tag the reviewed commit with v followed by its exact Cargo version, such as `v0.2.0`. Desktop builds tests both platforms. A matching tag creates a draft with the installer, portable ZIP, Universal DMG and SHA256SUMS.txt.
- Inspect extracted files and licenses. Compare hashes with `Get-FileHash -Algorithm SHA256` on Windows or `shasum -a 256 -c SHA256SUMS.txt` in a directory containing all assets on macOS.
- Edit the draft notes. Identify unsigned Windows builds and ad hoc signed, unnotarized macOS packages. Withhold unverified assets and regenerate checksums for the final set. Publish manually after review.
