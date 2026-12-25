//! The tour that follows the first-run setup: a few steps over the real pages,
//! each pointing at one control. Settings starts it again.

use crate::ctx::Ctx;
use crate::i18n::t;
use crate::ui::{Devices, Onboarding, Shell, Tour, TourTarget};
use slint::{ComponentHandle, Model};

const LIGHTING: i32 = 0;
const DEVICES: i32 = 1;
/// Tab of the devices page with the layout.
const LAYOUT_TAB: i32 = 1;

struct Step {
    page: i32,
    target: TourTarget,
    text: &'static str,
    /// There is nothing to point at without a device.
    needs_device: bool,
}

const STEPS: [Step; 5] = [
    Step {
        page: LIGHTING,
        target: TourTarget::Effects,
        text: "tour.go.effects",
        needs_device: false,
    },
    Step {
        page: LIGHTING,
        target: TourTarget::Inspector,
        text: "tour.inspector.title",
        needs_device: false,
    },
    Step {
        page: LIGHTING,
        target: TourTarget::Stage,
        text: "tour.go.stage",
        needs_device: true,
    },
    Step {
        page: DEVICES,
        target: TourTarget::Layout,
        text: "tour.go.layout",
        needs_device: true,
    },
    // The last one ends where the user will start.
    Step {
        page: LIGHTING,
        target: TourTarget::Settings,
        text: "tour.go.settings",
        needs_device: false,
    },
];

fn steps(devices: bool) -> Vec<&'static Step> {
    STEPS
        .iter()
        .filter(|step| devices || !step.needs_device)
        .collect()
}

pub fn init(ctx: &Ctx) {
    let ui = ctx.ui();
    let g = ui.global::<Tour>();
    let c = ctx.clone();
    g.on_start(move || start(&c));
    let c = ctx.clone();
    g.on_next(move || show(&c, c.ui().global::<Tour>().get_index() + 1));
    let c = ctx.clone();
    g.on_back(move || show(&c, c.ui().global::<Tour>().get_index() - 1));
    let c = ctx.clone();
    g.on_close(move || c.ui().global::<Tour>().set_active(false));
}

pub fn start(ctx: &Ctx) {
    show(ctx, 0);
}

fn show(ctx: &Ctx, index: i32) {
    let ui = ctx.ui();
    let g = ui.global::<Tour>();
    let shell = ui.global::<Shell>();
    let steps = steps(ui.global::<Devices>().get_rows().row_count() > 0);
    let index = index.max(0);
    let step = steps.get(index as usize);
    // Without the service there is no page to point at.
    let Some(step) = step.filter(|_| !shell.get_offline()) else {
        g.set_active(false);
        return;
    };
    if shell.get_page() != step.page {
        shell.set_page(step.page);
        ctx.set_page(step.page);
    }
    if step.target == TourTarget::Layout {
        ui.global::<Devices>().set_tab(LAYOUT_TAB);
    }
    g.set_index(index);
    g.set_count(steps.len() as i32);
    g.set_text(t(step.text).into());
    g.set_target(step.target);
    g.set_active(!ui.global::<Onboarding>().get_active());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_devices_the_tour_skips_what_is_not_there() {
        assert_eq!(steps(true).len(), STEPS.len());
        let short = steps(false);
        assert!(short.iter().all(|step| !step.needs_device));
        assert_eq!(short.last().unwrap().target, TourTarget::Settings);
    }

    #[test]
    fn every_step_has_a_text() {
        for step in &STEPS {
            assert_ne!(t(step.text), step.text);
        }
    }
}
