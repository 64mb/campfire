use super::html::Html;
use super::tag::{attrs, content_tag, content_tag_text};
use crate::{Locale, ViewContext};

pub fn language_picker(ctx: &ViewContext) -> Html {
    let language_label = ctx.text("Language", "Язык");
    let flag = content_tag_text("span", attrs().class("language-picker__flag").aria_hidden(), ctx.text("🇺🇸", "🇷🇺"));
    let label = content_tag_text("span", attrs().class("for-screen-reader"), ctx.text("Language: English", "Язык: русский"));
    let summary = content_tag("summary", attrs().class("btn").attr("title", language_label), &format!("{}{}", flag.0, label.0));
    let items = [(Locale::English, "🇺🇸 English"), (Locale::Russian, "🇷🇺 Русский")]
        .into_iter()
        .map(|(locale, label)| {
            let mut button = attrs()
                .class("language-picker__option")
                .type_("button")
                .attr("data-ui-language", locale.code())
                .attr("lang", locale.code());
            if locale == ctx.locale {
                button = button.attr("aria-current", "true");
            }
            content_tag_text("button", button, label).0
        })
        .collect::<String>();
    let menu = content_tag(
        "div",
        attrs().class("language-list-menu language-picker__menu shadow").data("popup_target", "menu").attr("aria-label", language_label),
        &items,
    );
    let details = attrs()
        .class("position-relative")
        .attr("data-ui-language-picker", "")
        .data("controller", "popup")
        .data("action", "keydown.esc->popup#close toggle->popup#toggle click@document->popup#closeOnClickOutside")
        .data("popup_orientation_top_class", "popup-orientation-top");
    content_tag("details", &details, &format!("{}{}", summary.0, menu.0))
}
