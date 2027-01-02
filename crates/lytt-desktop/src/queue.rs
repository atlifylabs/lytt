//! A persistent queue alongside the current page. Playback owns ordering,
//! the panel only caches the visible rows and the user's visibility choice.
use crate::{
    app::Lytt,
    icons::{LyttIcon as I, icon},
    player::Player,
    row::drag_grip,
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::ContextMenuExt,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};
use std::collections::HashMap;

pub(crate) struct QueuePanel {
    open: bool,
    follow_play: bool,
    rows: HashMap<EpisodeId, Episode>,
    scroll: UniformListScrollHandle,
    last_playing: Option<EpisodeId>,
}
impl QueuePanel {
    pub(crate) fn new(player: &Player) -> Self {
        let saved = player
            .catalog
            .engine
            .library_store()
            .note("queue-visible")
            .ok()
            .flatten();
        Self {
            open: saved
                .as_deref()
                .map_or(!player.queue.is_empty(), |s| s == "true"),
            follow_play: saved.is_none(),
            rows: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            last_playing: None,
        }
    }
    pub(crate) fn invalidate(&mut self, id: Option<EpisodeId>) {
        if let Some(id) = id {
            self.rows.remove(&id);
        } else {
            self.rows.clear();
        }
    }
    pub(crate) fn play_started(&mut self) {
        if self.follow_play {
            self.open = true;
        }
        self.last_playing = None;
    }
}

#[derive(Clone)]
struct DragTrack {
    id: EpisodeId,
    index: usize,
    title: SharedString,
}
impl DragTrack {
    // The preview lives exactly as long as this drag. Keep scrolling while
    // the pointer rests at an edge, even when no more move events arrive.
    fn scroll_at_edges(scroll: ScrollHandle, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |preview, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(45))
                    .await;
                if preview
                    .update_in(cx, |_, window, cx| {
                        let bounds = scroll.bounds();
                        let pos = window.mouse_position();
                        if !bounds.contains(&pos) {
                            return;
                        }
                        let step = if pos.y < bounds.top() + px(36.) {
                            px(18.)
                        } else if pos.y > bounds.bottom() - px(36.) {
                            -px(18.)
                        } else {
                            return;
                        };
                        let offset = scroll.offset();
                        let y = (offset.y + step).clamp(-scroll.max_offset().y, px(0.));
                        if y != offset.y {
                            scroll.set_offset(point(offset.x, y));
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
}

impl Render for DragTrack {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .rounded(t.radius)
            .bg(t.popover)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .cursor_grabbing()
            .child(drag_grip(t.muted_foreground))
            .child(
                div()
                    .max_w(px(245.))
                    .text_sm()
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

impl Lytt {
    pub(crate) fn show_queue(&mut self, cx: &mut Context<Self>) {
        if !self.panel.open {
            self.toggle_queue(cx);
        }
        cx.notify()
    }

    pub(crate) fn reveal_queued(&mut self, id: EpisodeId, cx: &mut Context<Self>) {
        self.show_queue(cx);
        if let Some(index) = self.player.queue.iter().position(|item| *item == id) {
            self.panel.last_playing = self.player.id();
            self.panel
                .scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    pub(crate) fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        self.panel.open = !self.panel.open;
        self.panel.follow_play = false;
        self.panel.last_playing = None;
        let _ = self.engine.library_store().set_note(
            "queue-visible",
            if self.panel.open { "true" } else { "false" },
        );
        cx.notify()
    }

    pub(crate) fn queue_toggle(&self, cx: &Context<Self>) -> AnyElement {
        let button = Button::new("show-queue")
            .cursor_pointer()
            .small()
            .icon(icon(I::Queue))
            .tooltip(format!(
                "{} queue · {}5",
                if self.panel.open { "Hide" } else { "Show" },
                crate::keys::COMMAND
            ))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_queue(cx)));
        (if self.panel.open {
            button.primary()
        } else {
            button.ghost()
        })
        .into_any_element()
    }

    pub(crate) fn render_queue(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.panel.open {
            return None;
        }
        let len = self.player.queue.len();
        let current = self.player.id();
        if current != self.panel.last_playing {
            self.panel.last_playing = current;
            if let Some(i) = current.and_then(|id| self.player.queue.iter().position(|t| *t == id))
            {
                self.panel.scroll.scroll_to_item(i, ScrollStrategy::Center);
            }
        }
        let t = cx.theme();
        let header = h_flex()
            .h(px(56.))
            .flex_none()
            .px_3()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Queue"))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(if current.is_some() {
                        format!("{} / {}", self.player.split(), self.player.manual)
                    } else {
                        self.player.manual.to_string()
                    }),
            )
            .when(self.player.manual > usize::from(current.is_some()), |row| {
                row.child(
                    Button::new("clear-queue")
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .label("Clear")
                        .tooltip("Clear explicitly queued tracks and keep playing the list")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.player.clear_queue();
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("close-queue")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(icon(I::X))
                    .tooltip("Close queue")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_queue(cx))),
            );
        let content = if len == 0 {
            v_flex()
                .items_center()
                .gap_3()
                .px_5()
                .pt_8()
                .text_sm()
                .text_center()
                .text_color(t.muted_foreground)
                .child(icon(I::Queue).size_6())
                .child("Choose Play next in queue or Play last in queue from a track’s menu.")
                .into_any_element()
        } else {
            uniform_list(
                "queue-list",
                len + usize::from(self.player.manual < len),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let boundary = this.player.manual;
                    range
                        .map(|i| {
                            if i == boundary && boundary < this.player.queue.len() {
                                let name = if this.player.name.is_empty() {
                                    "Next from Library".to_owned()
                                } else {
                                    format!("Next from {}", this.player.name)
                                };
                                return h_flex()
                                    .w_full()
                                    .h(px(60.))
                                    .px_3()
                                    .gap_2()
                                    .border_t_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(
                                                (this.player.queue.len() - boundary).to_string(),
                                            ),
                                    )
                                    .into_any_element();
                            }
                            this.queue_row(i - usize::from(i > boundary), cx)
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.panel.scroll)
            .size_full()
            .into_any_element()
        };
        Some(
            v_flex()
                .flex_none()
                .w(px((width * 0.265).clamp(242., 355.)))
                .h_full()
                .border_l_1()
                .border_color(t.border)
                .bg(t.popover)
                .child(header)
                .child(div().flex_1().min_h_0().overflow_hidden().child(content))
                .into_any_element(),
        )
    }

    fn queue_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(&id) = self.player.queue.get(index) else {
            return div().into_any_element();
        };
        if let std::collections::hash_map::Entry::Vacant(entry) = self.panel.rows.entry(id)
            && let Some(e) = self.engine.episode(id)
        {
            entry.insert(e);
        }
        let Some(track) = self.panel.rows.get(&id) else {
            return h_flex()
                .h(px(60.))
                .px_3()
                .text_xs()
                .child("Unavailable")
                .child(
                    Button::new(("forget", id as u64))
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .icon(icon(I::X))
                        .tooltip("Remove from queue")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.player.remove(id);
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let current = self.player.id() == Some(id);
        let available = current
            || self
                .player
                .catalog
                .availability(track)
                .preferred()
                .is_some();
        let t = cx.theme();
        let (hover, accent) = (t.list_hover, t.link);
        let title: SharedString = track.title.clone().into();
        let sub = if current {
            if self.player.view.error {
                "Playback stopped"
            } else if self.player.view.paused {
                "Paused"
            } else {
                "Now playing"
            }
        } else if !available {
            "Source offline"
        } else {
            track.by()
        };
        let scroll = self.panel.scroll.0.borrow().base_handle.clone();
        let drag = DragTrack {
            id,
            index,
            title: title.clone(),
        };
        let cover = self.row_picture(track, crate::row::Picture::Square, cx);
        h_flex()
            .id(("queued", index))
            .h(px(60.))
            .w_full()
            .gap_2()
            .pl_3()
            .pr_2()
            .when(current, |r| r.bg(t.list_active))
            .hover(|s| s.bg(hover))
            .cursor_grab()
            .on_drag(drag, move |drag, _, window, cx| {
                cx.new(|cx| {
                    DragTrack::scroll_at_edges(scroll.clone(), window, cx);
                    drag.clone()
                })
            })
            .drag_over::<DragTrack>(move |style, drag, _, _| {
                let s = style.cursor_grabbing();
                match drag.index.cmp(&index) {
                    std::cmp::Ordering::Equal => s,
                    std::cmp::Ordering::Greater => s.bg(hover).border_t_2().border_color(accent),
                    std::cmp::Ordering::Less => s.bg(hover).border_b_2().border_color(accent),
                }
            })
            .on_drop(cx.listener(move |this, drag: &DragTrack, _, cx| {
                this.player.reorder(drag.id, id);
                cx.notify();
            }))
            .child(if current {
                h_flex()
                    .w_4()
                    .child(icon(I::AudioLines).size_4())
                    .into_any_element()
            } else {
                h_flex()
                    .id(("grip", id as u64))
                    .w_4()
                    .h_full()
                    .cursor_grab()
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Drag to reorder").build(w, cx)
                    })
                    .child(drag_grip(t.muted_foreground))
                    .into_any_element()
            })
            .children(cover)
            .child(
                v_flex()
                    .id(("queued-title", id as u64))
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .when(available, |row| {
                        row.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if current {
                                    this.player.toggle();
                                } else {
                                    this.player.start(id);
                                }
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(t.muted_foreground)
                            .child(sub.to_owned()),
                    ),
            )
            .child(self.track_button(id, true, cx))
            .context_menu(self.track_menu(id, true, cx))
            .into_any_element()
    }
}
