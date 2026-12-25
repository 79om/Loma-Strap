//! The looks of the whole window: where the navigation goes and how clients are laid out. Colors are the theme's job.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nav {
    /// Big logo, filled pill.
    Side,
    /// Small logo, a bar marks the page, titles on top: like Windows 11's own apps.
    Fluent,
    /// Icons only.
    Rail,
    /// Tabs across the top.
    Top,
    /// Plain text.
    Text,
}

pub struct Skin {
    pub name: &'static str,
    pub about: &'static str,
    pub nav: Nav,
    /// Clients as big cards instead of rows.
    pub grid: bool,
    /// Corner radius.
    pub radius: f32,
    /// Everything in the console's font.
    pub mono: bool,
}

pub const SKINS: [Skin; 6] = [
    Skin { name: "Loma", about: "The original", nav: Nav::Side, grid: false, radius: 8.0, mono: false },
    Skin { name: "Fluent", about: "Like Windows 11", nav: Nav::Fluent, grid: false, radius: 6.0, mono: false },
    Skin { name: "Compact", about: "Icons only", nav: Nav::Rail, grid: false, radius: 8.0, mono: false },
    Skin { name: "Top bar", about: "Tabs up top", nav: Nav::Top, grid: false, radius: 10.0, mono: false },
    Skin { name: "Gallery", about: "Big previews", nav: Nav::Side, grid: true, radius: 12.0, mono: false },
    Skin { name: "Terminal", about: "Plain text", nav: Nav::Text, grid: false, radius: 0.0, mono: true },
];

impl Skin {
    pub fn logo(&self) -> f32 {
        match self.nav {
            Nav::Side => 100.0,
            Nav::Rail => 36.0,
            _ => 30.0,
        }
    }
}
