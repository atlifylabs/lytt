//! Keyboard-first library search. Build a snapshot off the UI thread once per
//! opening, then rank in memory and highlight just the visible rows.
use crate::{
    app::{Lytt, Selection},
    icons::{LyttIcon as I, icon},
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    notification::Notification,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use std::ops::Range;

#[derive(Clone, Copy)]
enum Target {
    Track(EpisodeId),
    Page(Selection),
}

struct Entry {
    target: Target,
    symbol: I,
    title: String,
    by: String,
    details: String,
    folded: String,
    title_end: usize,
    by_end: usize,
}

use atlify_gpui::search::fold;

impl Entry {
    fn new(target: Target, symbol: I, title: String, by: String, details: String) -> Self {
        let mut folded = fold(&title);
        let title_end = folded.len();
        folded.push('\n');
        folded.extend(by.chars().flat_map(char::to_lowercase));
        let by_end = folded.len();
        folded.push('\n');
        folded.extend(details.chars().flat_map(char::to_lowercase));
        Self {
            target,
            symbol,
            title,
            by,
            details,
            folded,
            title_end,
            by_end,
        }
    }

    fn track(e: Episode) -> Self {
        let symbol = match e.audio_category() {
            1 => I::AudioLines,
            2 => I::Book,
            _ => I::Music,
        };
        let mut by = e.by().to_owned();
        if !e.show.is_empty() && by != e.show {
            if !by.is_empty() {
                by.push_str("  ·  ");
            }
            by.push_str(&e.show);
        }
        let mut details = e.description;
        if let Some(name) = e
            .local_path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        {
            details.push(' ');
            details.push_str(name);
        }
        Self::new(Target::Track(e.id), symbol, e.title, by, details)
    }

    fn rank(&self, query: &str, terms: &[String]) -> Option<usize> {
        let title = &self.folded[..self.title_end];
        let visible = &self.folded[..self.by_end];
        if query.is_empty() || title == query {
            return Some(0);
        }
        if title.starts_with(query) {
            return Some(1);
        }
        let mut rank = 2;
        for word in terms {
            if title.contains(word) {
                continue;
            }
            if visible.contains(word) {
                rank = rank.max(3);
            } else if self.folded.contains(word) {
                rank = 4;
            } else {
                return None;
            }
        }
        Some(rank)
    }

    fn subtitle(&self, terms: &[String]) -> String {
        let visible = &self.folded[..self.by_end];
        let extra = &self.folded[self.by_end + 1..];
        let Some(start) = terms
            .iter()
            .filter(|s| !visible.contains(s.as_str()))
            .filter_map(|s| extra.find(s))
            .min()
        else {
            return self.by.clone();
        };
        // Convert a folded offset back to the original text for the excerpt.
        let orig = original_range(&self.details, start..start + 1).start;
        let left = self.details[..orig]
            .char_indices()
            .rev()
            .nth(22)
            .map_or(0, |(i, _)| i);
        let excerpt = self.details[left..].chars().take(105).collect::<String>();
        format!(
            "{}{}",
            if left > 0 { "…" } else { "" },
            excerpt.split_whitespace().collect::<Vec<_>>().join(" ")
        )
    }
}

// Lowercasing can expand one character (for example U+0130) or change its
// byte width. Highlight ranges must always include whole original characters.
fn original_range(text: &str, range: Range<usize>) -> Range<usize> {
    let (mut offset, mut start) = (0, 0);
    for (i, ch) in text.char_indices() {
        if offset <= range.start {
            start = i;
        }
        offset += atlify_gpui::search::fold_char(ch)
            .map(char::len_utf8)
            .sum::<usize>();
        if offset >= range.end {
            return start..i + ch.len_utf8();
        }
    }
    start..text.len()
}

#[derive(Default)]
pub(crate) struct Finder {
    entries: Vec<Entry>,
    results: Vec<usize>,
    terms: Vec<String>,
    selected: usize,
    scroll: UniformListScrollHandle,
    loading: Option<Task<()>>,
    failed: bool,
}

impl Finder {
    pub(crate) fn filter(&mut self, text: &str) {
        let query = fold(text.trim());
        self.terms = query.split_whitespace().map(str::to_owned).collect();
        self.selected = 0;
        let mut buckets: [Vec<usize>; 5] = Default::default();
        for (i, item) in self.entries.iter().enumerate() {
            if let Some(rank) = item.rank(&query, &self.terms) {
                buckets[rank].push(i);
            }
        }
        self.results.clear();
        self.results.extend(buckets.into_iter().flatten());
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
    fn item(&self, index: usize) -> Option<&Entry> {
        self.entries.get(*self.results.get(index)?)
    }
}

impl Lytt {
    pub(crate) fn search_trigger(&self, width: f32, cx: &Context<Self>) -> AnyElement {
        let p = atlify_gpui::AtlifyPalette::for_mode(cx.theme().is_dark());
        let key = if cfg!(target_os = "macos") {
            "⌘K"
        } else {
            "Ctrl+K"
        };
        atlify_gpui::search::trigger(
            p,
            width / 2.,
            34.,
            atlify_gpui::search::width(width),
            1.,
            "Search library…",
            key,
        )
        .on_click(cx.listener(|this, _, w, cx| this.find_track(w, cx)))
        .into_any_element()
    }

    pub(crate) fn find_track(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus_handle(cx).focus(window, cx);
        });
        let engine = self.engine.clone();
        // Dropping the dialog cancels the pending UI update, even on quick reopen.
        let loading = cx.spawn(async move |weak, cx| {
            let data = cx
                .background_executor()
                .spawn(async move {
                    engine.library_store().library().map(|tracks| {
                        let mut artists = std::collections::BTreeMap::new();
                        for e in &tracks {
                            let key = lytt_core::library::artist_key(e.by());
                            if !key.is_empty() {
                                artists.entry(key).or_insert_with(|| {
                                    Entry::new(
                                        Target::Page(Selection::Artist(e.id)),
                                        I::Headphones,
                                        e.by().to_owned(),
                                        "Artist".into(),
                                        String::new(),
                                    )
                                });
                            }
                        }
                        let mut entries: Vec<_> = tracks.into_iter().map(Entry::track).collect();
                        entries.extend(artists.into_values());
                        entries.extend(engine.playlists().into_iter().map(|p| {
                            Entry::new(
                                Target::Page(Selection::Playlist(p.id)),
                                I::Queue,
                                p.name,
                                format!(
                                    "Playlist  ·  {}",
                                    crate::format::count(p.track_count as usize, "track", "tracks")
                                ),
                                String::new(),
                            )
                        }));
                        entries.extend(engine.feeds().into_iter().map(|f| {
                            Entry::new(
                                Target::Page(Selection::Feed(f.id)),
                                I::AudioLines,
                                f.title,
                                "Discover".into(),
                                f.description,
                            )
                        }));
                        entries
                    })
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if let Some(f) = &mut this.finder {
                    f.loading = None;
                    f.failed = data.is_err();
                    f.entries = data.unwrap_or_default();
                    f.filter(this.search.read(cx).value().as_ref());
                    cx.notify();
                }
            });
        });
        self.finder = Some(Finder {
            loading: Some(loading),
            ..Default::default()
        });
        cx.notify();
    }

    fn dismiss_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn finder_key(
        &mut self,
        key: &str,
        primary: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(f) = &mut self.finder else {
            return false;
        };
        match key {
            "escape" => self.dismiss_search(w, cx),
            "k" | "f" if primary => self.search.read(cx).focus_handle(cx).focus(w, cx),
            "up" | "down" if !primary => {
                f.selected = f
                    .selected
                    .saturating_add_signed(if key == "up" { -1 } else { 1 })
                    .min(f.results.len().saturating_sub(1));
                f.scroll.scroll_to_item(f.selected, ScrollStrategy::Center);
                cx.notify();
            }
            "enter" | "return" if !primary => {
                if let Some(item) = f.item(f.selected) {
                    let target = item.target;
                    self.open_result(target, w, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn open_result(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        let search_ids: Vec<_> = self
            .finder
            .as_ref()
            .map(|f| {
                f.results
                    .iter()
                    .filter_map(|i| match f.entries[*i].target {
                        Target::Track(t) => Some(t),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.dismiss_search(w, cx);
        match target {
            Target::Page(selection) => self.select(selection, cx),
            Target::Track(id) => {
                if self.player.id() == Some(id) {
                    if self.player.view.paused || self.player.view.error {
                        self.player.toggle();
                    }
                } else if let Some(e) = self.engine.episode(id)
                    && self.player.catalog.availability(&e).preferred().is_some()
                {
                    self.player
                        .replace(search_ids, id, self.player.shuffle, "Search");
                    self.panel.play_started();
                } else {
                    w.push_notification(
                        Notification::new().message("Reconnect the source to play this track."),
                        cx,
                    );
                }
            }
        }
        cx.notify()
    }

    pub(crate) fn search_modal(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let f = self.finder.as_ref()?;
        let t = cx.theme();
        let count = f.results.len();
        let header = h_flex()
            .gap_2()
            .px_3()
            .py_3()
            .border_b_1()
            .border_color(t.border)
            .child(icon(I::Search).size_5().text_color(t.muted_foreground))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.search).small().appearance(false)),
            )
            .child(
                Button::new("dismiss-search")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(icon(I::X))
                    .tooltip("Close search · Esc")
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss_search(w, cx))),
            );
        let body = if count == 0 {
            let label = if f.loading.is_some() {
                "Searching library…"
            } else if f.failed {
                "Couldn’t read the library."
            } else if f.terms.is_empty() {
                "Your library is empty."
            } else {
                "No results. Try another title, artist or show."
            };
            div()
                .p_6()
                .text_sm()
                .text_color(t.muted_foreground)
                .child(label)
                .into_any_element()
        } else {
            uniform_list(
                "search-results",
                count,
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.filter_map(|i| this.search_row(i, cx)).collect()
                }),
            )
            .track_scroll(&f.scroll)
            .size_full()
            .into_any_element()
        };
        let footer = h_flex()
            .text_xs()
            .text_color(t.muted_foreground)
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(t.border)
            .child(
                div()
                    .flex_1()
                    .child(crate::format::count(count, "result", "results")),
            )
            .child("↑ ↓  Navigate       Enter  Open       Esc  Close");
        let card = div()
            .id("search-card")
            .w(px(570.))
            .max_w(relative(0.92))
            .h(px(480.))
            .max_h(relative(0.84))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border)
            .bg(t.popover)
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
            .child(footer);
        Some(
            deferred(
                div()
                    .id("search-overlay")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(black().opacity(0.28))
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss_search(w, cx)))
                    .child(card),
            )
            .into_any_element(),
        )
    }

    fn search_row(&self, index: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let f = self.finder.as_ref()?;
        let item = f.item(index)?;
        let target = item.target;
        let t = cx.theme();
        use atlify_gpui::search::{highlighted_inline_text, match_style};
        let p = atlify_gpui::AtlifyPalette::for_mode(t.is_dark());
        let query = f.terms.join(" ");
        let style = match_style(p);
        let subtitle = item.subtitle(&f.terms);
        Some(
            h_flex()
                .id(("search-result", index))
                .h(px(56.))
                .w_full()
                .px_4()
                .gap_3()
                .cursor_pointer()
                .when(index == f.selected, |r| r.bg(p.bg_surface_selected))
                .hover(|s| s.bg(t.list_hover))
                .child(icon(item.symbol).size_4().text_color(t.muted_foreground))
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_0p5()
                        .child(div().truncate().text_sm().child(highlighted_inline_text(
                            item.title.clone(),
                            &query,
                            style,
                        )))
                        .when(!subtitle.is_empty(), |row| {
                            row.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(highlighted_inline_text(subtitle, &query, style)),
                            )
                        }),
                )
                .when(index == f.selected, |r| {
                    r.child(
                        icon(match target {
                            Target::Track(_) => I::Play,
                            Target::Page(_) => I::Right,
                        })
                        .size_4(),
                    )
                })
                .on_click(cx.listener(move |this, _, w, cx| this.open_result(target, w, cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Finder, I, Target};
    fn doc(title: &str, by: &str, description: &str) -> Entry {
        Entry::new(
            Target::Track(1),
            I::Music,
            title.into(),
            by.into(),
            description.into(),
        )
    }
    #[test]
    fn curly_quotes_match_with_original_excerpts() {
        let d = doc("We’re here", "Us", "We’re back again");
        assert!(d.rank("we're", &["we're".into()]).is_some());
        let end = super::fold("We’re ").len();
        assert_eq!(
            &d.details[super::original_range(&d.details, end..end + 4)],
            "back"
        );
    }

    #[test]
    fn ranks_titles_first_and_finds_words_across_fields() {
        let mut f = Finder {
            entries: vec![
                doc("Night", "Field", "A fjord with a long description"),
                doc("Fjord crossing", "Field", ""),
                doc("Fjord", "Elsewhere", ""),
                doc("Quiet", "Fjord", ""),
            ],
            ..Default::default()
        };
        f.filter(" fjORD ");
        assert_eq!(f.results, [2, 1, 3, 0]);
        f.filter("field  fjord");
        assert_eq!(f.results, [1, 0]);
        assert!(f.item(1).unwrap().subtitle(&f.terms).contains("fjord"));
        f.filter("fjord unmatched");
        assert!(f.results.is_empty());
    }

    #[test]
    fn highlights_overlaps_and_expanding_lowercase_without_splitting_utf8() {
        let text = "Ås İSTANBUL · Ås";
        let words = ["å", "ås", "i", "stan", "tanbul"].map(String::from);
        let hits: Vec<_> = atlify_gpui::search::find_multi_token_ranges(text, &words.join(" "))
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(hits, ["Ås", "İSTANBUL", "Ås"]);
    }
}
