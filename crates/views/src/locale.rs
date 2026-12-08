#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    English,
    Russian,
}

impl Locale {
    pub fn from_preferences(cookie: Option<&str>, accept_language: Option<&str>) -> Self {
        match cookie {
            Some("en") => return Self::English,
            Some("ru") => return Self::Russian,
            _ => {}
        }

        let mut best = None;
        for preference in accept_language.unwrap_or_default().split(',') {
            let mut parts = preference.split(';');
            let language = parts.next().unwrap_or_default().trim().split('-').next().unwrap_or_default();
            let locale = if language.eq_ignore_ascii_case("ru") {
                Self::Russian
            } else if language.eq_ignore_ascii_case("en") {
                Self::English
            } else {
                continue;
            };
            let quality = match parts.next() {
                None => 1.0,
                Some(weight) => match weight.trim().strip_prefix("q=").and_then(|value| value.parse::<f32>().ok()) {
                    Some(quality) if quality > 0.0 && quality <= 1.0 => quality,
                    _ => continue,
                },
            };
            if best.is_none_or(|(highest, _)| quality > highest) {
                best = Some((quality, locale));
            }
        }
        best.map_or(Self::English, |(_, locale)| locale)
    }

    pub fn code(self) -> &'static str {
        self.text("en", "ru")
    }

    pub fn text<'a>(self, english: &'a str, russian: &'a str) -> &'a str {
        match self {
            Self::English => english,
            Self::Russian => russian,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Locale::{self, English, Russian};

    #[test]
    fn prefers_a_saved_language_then_the_best_supported_browser_language() {
        for (cookie, header, expected) in [
            (Some("ru"), "en-US", Russian),
            (Some("en"), "ru", English),
            (Some("fr"), "fr,ru-RU;q=0.8,en;q=0.5", Russian),
            (None, "RU-ru,en", Russian),
            (None, "ru;q=0.5,en;q=0.8", English),
            (None, "ru;q=0,en;q=0.5", English),
            (None, "ru;q=NaN,en;q=0.5", English),
            (None, "ja,es;q=0.8", English),
        ] {
            assert_eq!(Locale::from_preferences(cookie, Some(header)), expected, "{header}");
        }
    }
}
