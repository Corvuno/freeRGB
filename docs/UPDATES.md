# Installation, releases and updates

Windows setup is the project's own installer (`crates/freergb-installer`), packed by
`packaging/windows/build-installer.ps1`. The GitHub Package workflow produces an installer, SHA-256
sidecar and build manifest. Pushing a new workspace version to `main` starts the
Release workflow (it can also be started by hand). It builds and tests that commit,
uploads the packages to a **draft** and publishes it only after the installer
signature passes the updater's own check against its pinned key.

Setup installs machine-wide under Program Files and requests UAC elevation.
Shortcuts launch the GUI or the virtual demo; login startup
runs the background components. Setup prepares motherboard dependencies and the
protected service only when selected, with the exact `/WITHMAINBOARD` argument, or
to update a service that is already installed. It never does so on laptops.
Dependency downloads require pinned hashes
and Windows publisher verification. Fan control retains separate consent and
channel-identification gates; installing prerequisites does not certify hardware.

Setup refuses a legacy per-user installation before replacing files: remove it
through Windows Apps first. Elevated setup never runs HKCU vendor-uninstaller
commands. Upgrade/removal uses guarded shutdown of the installed daemon and an
exact-path tray helper; unrelated copies remain running. Failure to stop the
installed components prevents removal. Profiles under `%APPDATA%\freeRGB` survive
uninstallation. See `INSTALL.md` for lifecycle tests and `MAINBOARD_INSTALLATION.md`
for protected-service behavior.

The GUI and the installer use `freergb-update` and the fixed `leotrax3d/freeRGB` GitHub repository.
They read the `v…` version tags and then the release of the newest one that fits; a
newer tag without a public release is skipped. The number of files in the `modules`
release therefore does not matter. Versions up to `0.1.0-beta.9` read the list of all
releases instead and stop finding updates once it exceeds 1 MiB, so the `modules`
release must stay small while they are in use (`docs/HARDWARE_MODULES.md`).
Stable builds accept only stable versions, prerelease builds the same prerelease
channel or promotion to stable. The highest SemVer version wins. Drafts, rolling/non-version tags, other prerelease channels and
downgrades are excluded. A newer eligible release with invalid asset metadata
fails closed rather than silently falling back. The exact versioned Windows
installer and GitHub asset SHA-256 digest are required. A detached signature asset
named `<installer filename>.sig` must contain exactly 64 raw Ed25519 signature
bytes. The signature covers the UTF-8 message (including the final newline):

```text
freeRGB-installer-v1
windows-x86_64
<canonical SemVer version>
<decimal size in bytes>
<lowercase SHA-256 hex>
```

The verifier uses only the public key pinned in the updater binary, never a key
from online metadata, configuration or environment. Verification is offline and
required before staging and again before launch, alongside hashing the actual
installer. The signature is retained in serialized update state. GitHub metadata
alone cannot authorize installation, even when its size and hash match a payload.

Since `0.1.0-beta.9` the updater pins the freeRGB release public key
`35b989d78efd8873cb74b8d5f7ca419a94fcbec23593d1fc6c7f288e2bd3fb78` (the same key as
`crates/freergb-modules/keys/release-keys.txt` that signs the module catalog).
Installers and updates are signed with the matching private key, held only by the
project owner and, for automatic releases, as the repository secret
`FREERGB_MODULE_SIGNING_KEY`. It never enters the repository or CI logs. Any
other key, a missing or altered signature fails closed. Tests also generate fixture
keys. The **Release key check** workflow derives the public key from the secret and
fails unless every pinned copy matches and the updater accepts a test signature.

`0.1.0-beta.5` to `0.1.0-beta.8` pin the previous key (`23469f6b…`), whose private
part was lost. They reject every later release, so those installations need one
manual installation of `0.1.0-beta.9` or newer. Automatic updates work again from
there.

### Signing a release

With the secret set, the Release workflow signs the installer itself. Without it,
the publish job fails and leaves an unsigned draft. Then either set the secret and
re-run the failed job, or sign offline: download the installer from the draft, run
`freergb-module-tool sign-installer --key <private key file> --installer <setup.exe>
--version <version>`, add the resulting `.sig` to the draft and re-run the failed
job. Do not publish the draft by hand: installed versions stop at the newest
release and report an error when it has no valid signature.

HTTPS downloads are bounded to 256 MiB and use exclusively created staging files.
The installer is hashed before staging and again before launch. On Windows the
verified file handle denies modification/deletion through the synchronous launch
handoff; DOS/UNC paths support spaces and Unicode. `ShellExecuteW` with `runas`
requests UAC explicitly. Cancellation/failure returns an error; installation remains
a visible user action. Native UAC acceptance is still required.

Settings → Updates in the GUI offers manual check, download and install. The
automatic check and download is opt-in (at startup and every six hours while
running); installing stays a manual step. The preference is `automatic-updates.json`;
staged files live in the per-user config `updates/` directory. The installer also
checks for a newer signed release when it starts and offers to run that instead
(`FREERGB_SETUP_NO_UPDATE=1` turns this off). No Git checkout is modified.

`FREERGB_GITHUB_TOKEN` may supply authorized API access and is not persisted by the
application. Access/not-found errors do not imply that the repository is private.
There is no completed live version-to-version acceptance yet.

Release tooling pins Rust, Node and action commits. Preflight checks
version/tag parity, release notes, trust anchors, exact artifact set, checksums and
clean source provenance. The build manifest records the source commit, tools,
installer Authenticode status and shipped executable hashes. The module source
archive is independently built with a normalized lock containing only original
package versions/checksums. This is not a claim of bit-identical executable builds.

No freeRGB publisher Authenticode certificate is configured. The detached Ed25519
verification above is independent of GitHub metadata and does not establish an
Authenticode/SmartScreen identity. SmartScreen, signed publication, cross-version
upgrade/rollback and native installer/UAC validation remain release decisions or
gates described in `BETA_READINESS_AUDIT.md`.

## Failure recovery simulation (WS4)

`cargo test -p freergb-update --locked` exercises the production transfer and
verification functions with interrupted readers, short/oversized/corrupt bytes,
and a short write followed by simulated disk-full failure. Failed transfers remove
their temporary file and preserve any existing verified destination. A leftover
partial file cannot pass verification as the destination; tampering after staging
is rejected by the same verification used before launch.

A separate disk-backed installer model upgrades synthetic 0.1.0 bytes to 0.2.0,
rejects a partial image before swapping, restores the exact old bytes after a
simulated failed start, and succeeds on retry. It executes no installer or child
process. This is model evidence, not implementation or acceptance of automatic
rollback in Windows Setup. Updater tests reject missing, malformed, wrong-key and
altered signatures and changes to signed metadata; they never launch an installer.

Native modules and plugins are trusted executable code. Separate processes and
broker protocol checks do not provide an OS sandbox against malicious native code.
Signatures establish authorization by a trusted key, not confinement or code safety.

### Owner acceptance steps

On a disposable Windows VM, retain a snapshot and install the previous released
version with test profiles. Upgrade through the visible updater to the next
version, confirm the reported version and preserved profiles, then exercise UAC
cancellation, interrupted download and insufficient disk space. Check that no
partial installer launches. With the installer maintainer, inject a failed new
start and verify the documented recovery procedure and prior profile/image state.
Record results before claiming real cross-version or rollback acceptance. No such
installation, service change or hardware write was performed for WS4.
