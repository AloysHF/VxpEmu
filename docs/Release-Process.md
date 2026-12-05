# Release Process

## Versioning

The workspace version (`Cargo.toml` `[workspace.package]`) is the single
source; all crates inherit it. Releases are tagged `vX.Y.Z` on `master`.

## Tagged releases

Pushing a `v*` tag runs the Release workflow, which builds every platform
from the nightly matrix and publishes a GitHub release with:

- Standalone binaries: Windows x86_64, macOS x86_64/aarch64, Linux
  x86_64/aarch64
- Libretro cores for all platforms including the 32-bit targets (i686 and
  armhf build the core only)
- Android, iOS, webOS, and EmulatorJS core bundles

## Rolling nightly

Every push to `master` (plus a 20:00 UTC cron) rebuilds the same matrix
into the rolling `nightly-build` prerelease, so users can track `master`
without waiting for a tag. The Pages deployment picks up the EmulatorJS
core from the nightly release.

## Checklist for cutting a release

1. Update the workspace version and the `display_version` /
   `display_name` fields in `crates/vxpemu-libretro/vxpemu_libretro.info`
   if needed
2. Update `docs/Game-Compatibility.md` rows verified since the last tag
3. Update the curated gallery entries in `site/js/main.js` if the featured
   captures changed
4. Confirm CI green on `master`
5. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`
6. Verify the Release workflow artifacts and notes
