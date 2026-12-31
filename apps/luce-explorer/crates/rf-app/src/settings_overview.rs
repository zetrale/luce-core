//! Shared links and new-setting markers for the compact settings view.
use std::cell::RefCell;

use gpui::{App, AnyElement, InteractiveElement as _, IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px};
use rf_ui::tokens::{icon, space, typography};
use rf_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, v_flex};


use crate::settings_nav::{Place, Sub};
use crate::settings_view::{mark_found, open_place, path_text};
use crate::t;
use crate::theme::{self, Palette};

/// The settings to new versions' settings: what the last update added or renamed, shown with a dot (design 4.10). Empty until a
/// release fills it (M31 draws the dots in the pages too); the part is left out while it is empty.
pub(crate) const NEW_IN: &[(&str, &str)] = &[];

/// Whether the row with this title (as shown) is a setting the running version added or renamed: its title gets the dot (design
/// 4.3, M31). Nothing to look up while the table is empty; else the titles are worked out once per language.
pub(crate) fn is_new_title(title: &str) -> bool {
    if NEW_IN.is_empty() {
        return false;
    }
    thread_local! {
        static NEW_TITLES: RefCell<Option<(crate::i18n::Lang, Vec<String>)>> = const { RefCell::new(None) };
    }
    let lang = crate::i18n::active();
    NEW_TITLES.with(|n| {
        let mut n = n.borrow_mut();
        if n.as_ref().is_none_or(|(l, _)| *l != lang) {
            let titles = NEW_IN
                .iter()
                .filter(|(_, v)| new_in_this_version(v, env!("CARGO_PKG_VERSION")))
                .filter_map(|(f, _)| crate::settings_view::row_of_id(f).and_then(|r| r.1))
                .collect();
            *n = Some((lang, titles));
        }
        n.as_ref().is_some_and(|(_, t)| t.iter().any(|x| x == title))
    })
}

/// Whether a `NEW_IN` version is the running one (a beta of it counts: "1.3.5-beta.1" is new in 1.3.5).
fn new_in_this_version(version: &str, running: &str) -> bool {
    let core = |v: &str| v.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("").to_string();
    core(version) == core(running)
}

/// Opens a page and marks the row there, as a search result does.
fn go(sub: Sub, mark: Option<String>, window: &mut Window, cx: &mut App) {
    open_place(Place::sub(sub), cx);
    if let Some(m) = mark {
        mark_found(m, window, cx);
    }
    window.refresh();
}

/// The chevron that goes to a setting's home, with the home's path as its tip.
pub(crate) fn go_button(p: &Palette, id: (&'static str, usize), sub: Sub, mark: Option<String>) -> AnyElement {
    let pp = *p;
    div()
        .id(id)
        .flex_shrink_0()
        .p_1()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .hover(move |d| d.bg(pp.pressed))
        .tooltip(move |_, cx| rf_ui::tooltip::text(path_text(sub), cx))
        .child(Icon::new(L::ChevronRight).size(icon::SM).text_color(p.text_secondary))
        .on_click(move |_, window, cx| go(sub, mark.clone(), window, cx))
        .into_any_element()
}
