# Shared look

Slint files used by every freeRGB window (the app and the installer), modelled on
shadcn/ui. This folder is not a Rust crate; each program compiles the files itself:

```rust
// build.rs
slint_build::CompilerConfiguration::new()
    .with_style("fluent".into())
    .with_library_paths([("freergb".to_owned(), manifest_dir.join("../freergb-ui/ui"))].into());
```

```slint
import { Theme, Tr } from "@freergb/theme.slint";
import { Button, Card, Switch } from "@freergb/kit.slint";
import { Icons } from "@freergb/icons.slint";
import "../../freergb-ui/fonts/Inter-Regular.ttf";
```

- `ui/theme.slint`: colours, radii, text sizes and `Tr` (translated texts; the program
  sets its callbacks).
- `ui/kit.slint`: controls. It depends on the theme and the icons only, never on a page
  of an app. Renaming a control breaks the installer.
- `ui/icons/`: Lucide icons (ISC, see `ui/icons/LICENSE`).
- `fonts/`: Inter (OFL, see `fonts/Inter-OFL.txt`).

A program with these files must show the `AboutSlint` widget (Slint Royalty-free
licence 2.0).
