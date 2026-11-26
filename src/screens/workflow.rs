//! Dispatch for the four workflow steps.

use gpui::{Context, Div};

use crate::app::{AicutApp, Step};
use crate::theme::Theme;

pub fn render(app: &AicutApp, step: Step, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    match step {
        Step::Assets => crate::screens::assets_page::render(app, t, cx),
        Step::Reference => crate::screens::reference_page::render(app, t, cx),
        Step::Editor => crate::screens::editor_page::render(app, t, cx),
        Step::Export => crate::screens::export_page::render(app, t, cx),
    }
}
