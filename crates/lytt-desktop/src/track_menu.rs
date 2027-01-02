//! Both mouse entry points build the same menu from the latest catalog state.
use crate::{
    app::{Lytt, Selection},
    dialogs::{self, Confirmation},
    icons::{LyttIcon as I, icon},
};
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    notification::Notification,
};
use gpui_kit::*;
use lytt_core::{Episode, EpisodeId};

impl Lytt {
    pub(crate) fn track_button(
        &self,
        id: EpisodeId,
        queue: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = if queue { "queue-menu" } else { "track-menu" };
        Button::new((key, id as u64))
            .small()
            .ghost()
            .icon(icon(I::More))
            .tooltip("Track options")
            .dropdown_menu_with_anchor(Anchor::TopRight, self.track_menu(id, queue, cx))
            .into_any_element()
    }

    pub(crate) fn track_menu(
        &self,
        id: EpisodeId,
        queue: bool,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static + use<>
    {
        let weak = cx.entity().downgrade();
        move |menu, _, cx| {
            let Some(entity) = weak.upgrade() else {
                return menu;
            };
            let this = entity.read(cx);
            let Some(e) = this.engine.episode(id) else {
                return menu;
            };
            let status = this.player.catalog.availability(&e);
            let current = this.player.id() == Some(id);
            let busy = e.state.is_busy()
                || this.downloading.contains_key(&id)
                || this.backing_up.contains(&id);
            let action =
                |name: &'static str,
                 glyph: I,
                 op: fn(&mut Lytt, Episode, &mut Window, &mut Context<Lytt>)| {
                    let weak = weak.clone();
                    PopupMenuItem::new(name)
                        .icon(icon(glyph))
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(track) = this.engine.episode(id) {
                                    // A dialog must restore focus to the player, never the dismissed popup.
                                    this.focus.focus(window, cx);
                                    op(this, track, window, cx);
                                    cx.notify();
                                }
                            });
                        })
                };
            let mut menu = menu.min_w(px(222.)).max_h(px(385.)).scrollable(true);
            let library = e.local_path.is_some()
                || e.library.audio_id.is_some()
                || e.on_device()
                || e.library.stored;
            if library {
                let (label, heart) = if e.library.liked {
                    ("Remove from Liked", I::Liked)
                } else {
                    ("Like", I::Heart)
                };
                menu = menu.item(action(label, heart, |this, e, _, _| {
                    if this
                        .engine
                        .library_store()
                        .set_liked(e.id, !e.library.liked)
                        .is_ok()
                    {
                        this.panel.invalidate(Some(e.id));
                        this.reload_episodes();
                    }
                }));
                if !current {
                    menu = menu
                        .item(
                            action("Play next", I::NextInQueue, |this, e, _, cx| {
                                this.player.play_next(e.id);
                                this.reveal_queued(e.id, cx);
                            })
                            .disabled(status.preferred().is_none()),
                        )
                        .item(
                            action("Play last in queue", I::AddQueue, |this, e, _, cx| {
                                this.player.enqueue(e.id);
                                this.reveal_queued(e.id, cx);
                            })
                            .disabled(status.preferred().is_none()),
                        );
                }
            }
            if let Some(i) = this.player.queue.iter().position(|track| *track == id) {
                if queue {
                    menu = menu
                        .item(
                            action("Move up", I::Up, |this, e, _, _| {
                                this.player.move_in_queue(e.id, -1)
                            })
                            .disabled(i == 0),
                        )
                        .item(
                            action("Move down", I::Down, |this, e, _, _| {
                                this.player.move_in_queue(e.id, 1)
                            })
                            .disabled(i + 1 == this.player.queue.len()),
                        );
                }
                if !current {
                    menu = menu.item(action("Remove from queue", I::Minus, |this, e, _, _| {
                        this.player.remove(e.id)
                    }));
                }
            }
            if library {
                menu = menu.separator();
            }
            menu = menu.item(action("Add to playlist…", I::Plus, |this, e, w, cx| {
                dialogs::pick_playlists(w, cx, this.engine.clone(), e.id, e.title);
            }));
            if !queue && matches!(this.selection, Selection::Playlist(_)) {
                menu = menu.item(action("Remove from playlist", I::Minus, |this, e, _, _| {
                    if let Selection::Playlist(pid) = this.selection {
                        this.engine.remove_from_playlist(pid, e.id);
                    }
                }));
            }
            if !library {
                return menu.item(
                    action(
                        "Download to library",
                        I::ArrowDownToLine,
                        |this, e, _, _| this.engine.download(e.id),
                    )
                    .disabled(busy),
                );
            }
            let phone =
                this.player.catalog.phone_download(&e) && (e.library.stored || status.local);
            let local = status.local
                && e.library.pinned
                && e.library.file_stamp.is_some()
                && (e.library.stored || status.peer_online);
            let sole = status.local && !e.library.stored && !e.on_device();
            let backup = status.local && !e.library.stored && this.player.catalog.home.enabled();
            if status.can_download() || backup || local || phone || sole {
                menu = menu.separator();
            }
            if status.can_download() {
                menu = menu.item(
                    action(
                        "Download for offline",
                        I::ArrowDownToLine,
                        |this, e, w, cx| this.save_offline(e, w, cx),
                    )
                    .disabled(busy),
                );
            }
            if backup {
                menu = menu.item(
                    action("Back up to Heim", I::Home, |this, e, w, cx| {
                        this.backup_one(e.id, w, cx)
                    })
                    .disabled(busy),
                );
            }
            if local {
                menu = menu.item(
                    action(
                        "Remove from this computer…",
                        I::Computer,
                        |this, e, w, cx| this.remove_copies(e.id, true, false, w, cx),
                    )
                    .disabled(current || busy),
                );
            } else if sole {
                menu = menu.item(
                    action("Delete download…", I::Trash, Self::confirm_delete)
                        .disabled(current || busy),
                );
            }
            if phone {
                if this.storage.phone.as_ref().is_some_and(|p| p.manageable) {
                    menu = menu.item(
                        action("Remove from phone…", I::Smartphone, |this, e, w, cx| {
                            this.remove_copies(e.id, false, true, w, cx)
                        })
                        .disabled(busy),
                    );
                    if local && e.library.stored {
                        menu = menu.item(
                            action("Remove both downloads…", I::Trash, |this, e, w, cx| {
                                this.remove_copies(e.id, true, true, w, cx)
                            })
                            .disabled(current || busy),
                        );
                    }
                } else {
                    menu = menu.item(action(
                        "Manage phone storage…",
                        I::Smartphone,
                        |this, _, _, cx| this.preferences(crate::settings::Page::Storage, cx),
                    ));
                }
            }
            menu
        }
    }

    fn confirm_delete(&mut self, e: Episode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stamp) = e
            .local_path
            .as_deref()
            .and_then(|path| lytt_core::library::file_stamp(path).ok())
        else {
            return;
        };
        let weak = cx.entity().downgrade();
        dialogs::confirm(
            window,
            cx,
            "Delete this download?",
            e.title.clone(),
            "This deletes the audio in Lytt’s library on this computer. It may be the last copy. Files you imported from elsewhere stay in place.",
            Confirmation::Remove("Delete"),
            move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.player.id() == Some(e.id)
                        || this.downloading.contains_key(&e.id)
                        || this.backing_up.contains(&e.id)
                        || this.engine.delete_single_download(&e, &stamp).is_err()
                    {
                        window.push_notification(
                            Notification::new()
                                .message("The track changed or is in use. The download was kept."),
                            cx,
                        );
                        return;
                    }
                    this.player.remove(e.id);
                    this.panel.invalidate(Some(e.id));
                    this.reload_episodes();
                    cx.notify();
                });
            },
        );
    }
}
