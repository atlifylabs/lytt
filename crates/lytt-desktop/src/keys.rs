//! Player shortcuts only own unmodified keys while the listening surface has focus.
use crate::{
    app::{Lytt, Selection},
    settings::Page,
};
use gpui_kit::*;

pub(crate) const COMMAND: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

impl Lytt {
    pub(crate) fn preferences(&mut self, page: Page, cx: &mut Context<Self>) {
        self.settings_page = page;
        self.select(Selection::Settings, cx);
        cx.notify();
    }
    pub(crate) fn keyboard(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if ks.modifiers.alt {
            return false;
        }
        let primary = if cfg!(target_os = "macos") {
            ks.modifiers.platform
        } else {
            ks.modifiers.control
        };
        let key = ks.key.as_str();
        if self.finder.is_some() {
            return self.finder_key(key, primary, window, cx);
        }
        if ks.modifiers.shift {
            if !primary && matches!(key, "left" | "right") && self.player.id().is_some() {
                self.player.jump(key == "right", 30_000);
                cx.notify();
                return true;
            }
            return false;
        }
        if primary || key == "f1" || key == "f5" {
            match key {
                "k" | "f" => self.find_track(window, cx),
                "n" => self.open_add(window, cx),
                "r" | "f5" => self.engine.refresh_all(),
                "1" => self.select(Selection::Music, cx),
                "2" => self.select(Selection::Podcasts, cx),
                "3" => self.select(Selection::Audiobooks, cx),
                "4" => self.select(Selection::Playlists, cx),
                "5" => self.toggle_queue(cx),
                "6" => self.select(Selection::Latest, cx),
                "," => self.preferences(Page::General, cx),
                "/" | "f1" => self.preferences(Page::Shortcuts, cx),
                "left" | "right" if self.player.id().is_some() => {
                    self.player.step(if key == "left" { -1 } else { 1 }, false)
                }
                _ => return false,
            }
        } else if self.focus.is_focused(window) && !ks.modifiers.control && !ks.modifiers.platform {
            match key {
                "space" | " " if self.player.id().is_some() || !self.player.queue.is_empty() => {
                    self.player.toggle()
                }
                "left" | "right" if self.player.id().is_some() => {
                    self.player.skip_ten(key == "right");
                }
                "up" | "down" if self.player.id().is_some() => {
                    self.player
                        .set_volume(self.player.volume + if key == "up" { 0.05 } else { -0.05 });
                    self.player.save_volume();
                    self.volume.update(cx, |slider, cx| {
                        slider.set_value(self.player.volume * 100., window, cx)
                    });
                }
                _ => return false,
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }
}
