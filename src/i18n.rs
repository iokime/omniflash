#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Pl,
    En,
}

impl Lang {
    pub fn is_pl(self) -> bool {
        self == Lang::Pl
    }

    pub fn toggle(self) -> Self {
        match self {
            Lang::Pl => Lang::En,
            Lang::En => Lang::Pl,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Pl => "PL | en",
            Lang::En => "pl | EN",
        }
    }
}

pub fn t<'a>(lang: Lang, pl: &'a str, en: &'a str) -> &'a str {
    if lang.is_pl() {
        pl
    } else {
        en
    }
}
