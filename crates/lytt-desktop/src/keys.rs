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
    pub(crate) fn find_track(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(Selection::Search, cx);
        self.search.read(cx).focus_handle(cx).focus(window, cx);
    }
    pub(crate) fn keyboard(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus.contains_focused(window, cx) || ks.modifiers.alt {
            return false;
        }
        let primary = if cfg!(target_os = "macos") {
            ks.modifiers.platform
        } else {
            ks.modifiers.control
        };
        let key = ks.key.as_str();
        if key == "escape" && self.selection == Selection::Search {
            self.focus.focus(window, cx);
            self.select(self.search_return, cx);
            return true;
        }
        if key == "enter"
            && self.selection == Selection::Search
            && self.search.read(cx).focus_handle(cx).is_focused(window)
        {
            self.focus.focus(window, cx);
            self.play_list(None, false, cx);
            return true;
        }
        if ks.modifiers.shift {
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
                "5" => self.select(Selection::Queue, cx),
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
                    let v = &self.player.view;
                    self.player.seek(if key == "left" {
                        v.pos.saturating_sub(10000)
                    } else {
                        v.pos.saturating_add(10000).min(v.total.saturating_sub(1))
                    });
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
