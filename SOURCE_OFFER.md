# Source code for downloadable modules

freeRGB hardware modules are separate programs that the application can download
on request. Modules ported from OpenRGB and similar projects are licensed under
the GNU General Public License, version 2 or (at your option) any later version
(GPL-2.0-or-later). Each module's license is stated in its `module-info.json`
and its `COPYING` file, and its origin in its `PROVENANCE.md`.

The freeRGB core application is not licensed under the GPL (see `NOTICE`).

## Where the source is

For every module binary package

    freergb-module-<module-id>-<version>-<target>.zip

the matching source is published at the same place, the `modules` release of
https://github.com/leotrax3d/freeRGB/releases/tag/modules, as

    freergb-module-<module-id>-<version>-source.zip

The source archive is produced by the same CI workflow from the same commit. It
contains the module sources, the workspace files needed to build it and the
license texts, and the workflow builds each module from its archive before
publishing it. Module sources are also in the repository under
`modules/<module-id>/`.

## If a source archive is missing

If you received a module binary and cannot get its source archive from the
location above, open an issue at https://github.com/leotrax3d/freeRGB/issues
with the module id, the version and the file name. You will get the complete
source for that version free of charge, for at least three years after the
version was last distributed.

This text was written by the project and not reviewed by a lawyer.
