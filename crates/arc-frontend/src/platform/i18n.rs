use gettextrs::{bind_textdomain_codeset, bindtextdomain, setlocale, textdomain, LocaleCategory};
use std::fmt::Display;

const DOMAIN: &str = "arc-frontend";

pub fn init() {
    unsafe {
        setlocale(LocaleCategory::LcAll, "");
    }
    let built = env!("ARC_LOCALE_DIR");
    if !built.is_empty() && std::path::Path::new(built).is_dir() {
        let _ = bindtextdomain(DOMAIN, built);
    }
    let _ = bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = textdomain(DOMAIN);
}

pub fn fill(template: String, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            if let Some(index) = chars.peek().and_then(|d| d.to_digit(10)) {
                if let Some(arg) = (index as usize).checked_sub(1).and_then(|i| args.get(i)) {
                    chars.next();
                    out.push_str(&arg.to_string());
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

#[macro_export]
macro_rules! tr {
    ($msgid:literal) => {
        gettextrs::gettext($msgid)
    };
    ($msgid:literal, $($arg:expr),+ $(,)?) => {
        $crate::platform::i18n::fill(gettextrs::gettext($msgid), &[$(&$arg),+])
    };
}

#[macro_export]
macro_rules! trc {
    ($context:literal, $msgid:literal, $($arg:expr),+ $(,)?) => {
        $crate::platform::i18n::fill(gettextrs::pgettext($context, $msgid), &[$(&$arg),+])
    };
}

#[macro_export]
macro_rules! trn {
    ($singular:literal, $plural:literal, $count:expr) => {{
        let count = $count;
        $crate::platform::i18n::fill(
            gettextrs::ngettext($singular, $plural, count as u32),
            &[&count],
        )
    }};
}
