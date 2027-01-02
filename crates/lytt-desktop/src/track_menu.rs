//! Both mouse entry points build the same menu from the latest catalog state.
use crate::{
    app::{Lytt, Selection},
    dialogs::{self, Confirmation},
    icons::{LyttIcon as I, icon},
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    notification::Notification,
    v_flex,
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
        move |menu, window, cx| {
            let Some(entity) = weak.upgrade() else {
                return menu;
            };
            let this = entity.read(cx);
            let Some(e) = this.engine.episode(id) else {
                return menu;
            };
            let status = this.player.catalog.availability(&e);
            let current = this.player.id() == Some(id);
            let busy = e.state.is_busy() || this.downloading.contains_key(&id);
            let action =
                |name: &'static str,
                 glyph: I,
                 op: fn(&mut Lytt, Episode, &mut Window, &mut Context<Lytt>)| {
                    let weak = weak.clone();
                    let item = PopupMenuItem::new(name);
                    let item = if matches!(glyph, I::Plus | I::Minus) {
                        item
                    } else {
                        item.icon(icon(glyph))
                    };
                    item.on_click(move |_, window, cx| {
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
                        if let Some(key) = &e.library.audio_id {
                            let _ = this.sync_node.like(key, !e.library.liked);
                        }
                        this.panel.invalidate(Some(e.id));
                        this.reload_episodes();
                    }
                }));
                if !current {
                    menu = menu
                        .item(
                            action("Play next in queue", I::NextInQueue, |this, e, _, cx| {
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
            if !current && this.player.queue.contains(&id) {
                menu = menu.item(action("Remove from queue", I::Minus, |this, e, _, _| {
                    this.player.remove(e.id)
                }));
            }
            if library {
                menu = menu.separator();
            }
            let in_playlist = matches!(this.selection, Selection::Playlist(_));
            let manage_phone = this.storage.phone.as_ref().is_some_and(|p| p.manageable);
            let phone =
                this.player.catalog.phone_download(&e) && (e.library.stored || status.local);
            let playlists = this.playlists.clone();
            let memberships = this.engine.playlists_for_episode(id);
            let can_group = !lytt_core::library::artist_key(e.by()).is_empty();
            let artist = e.by().to_string();
            let category = e.library.track_override;
            let rule = e.library.artist_override;
            let owner = weak.clone();
            let engine = this.engine.clone();
            let create = move || {
                let engine = engine.clone();
                PopupMenuItem::new("New playlist…").on_click(move |_, w, cx| {
                    let engine = engine.clone();
                    dialogs::prompt_text(
                        w,
                        cx,
                        "New playlist",
                        "Playlist name",
                        "",
                        "Create",
                        move |name, _, _| {
                            if let Some(pid) = engine.create_playlist(name) {
                                engine.add_to_playlist(pid, id);
                            }
                        },
                    );
                })
            };
            if playlists.is_empty() {
                menu = menu.item(create());
            } else {
                menu = menu.submenu("Add to playlist", window, cx, move |mut submenu, _, _| {
                    submenu = submenu
                        .max_h(px(320.))
                        .scrollable(true)
                        .item(create())
                        .separator();
                    for pl in &playlists {
                        let pid = pl.id;
                        let member = memberships.contains(&pid);
                        let view = owner.clone();
                        submenu = submenu.item(
                            PopupMenuItem::new(pl.name.clone())
                                .checked(member)
                                .on_click(move |_, w, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.focus.focus(w, cx);
                                        if this.engine.playlists_for_episode(id).contains(&pid) {
                                            this.engine.remove_from_playlist(pid, id);
                                        } else {
                                            this.engine.add_to_playlist(pid, id);
                                        }
                                    });
                                }),
                        );
                    }
                    submenu
                });
            }
            if library {
                if can_group {
                    menu = menu.item(action("Go to artist", I::Headphones, |this, e, _, cx| {
                        this.select(Selection::Artist(e.id), cx)
                    }));
                }
                let owner = weak.clone();
                menu = menu.submenu("Set category", window, cx, move |mut submenu, _, _| {
                    for all in [false, true] {
                        if all && !can_group {
                            continue;
                        }
                        let selected = if all { rule } else { category };
                        submenu = if all {
                            submenu
                                .separator()
                                .label(format!("All by {artist} · now and later"))
                        } else {
                            submenu.label("This track")
                        };
                        for (title, value) in [
                            ("Music", Some(0)),
                            ("Podcasts", Some(1)),
                            ("Audiobooks", Some(2)),
                            ("Reset", None),
                        ] {
                            if value.is_none() && selected.is_none() {
                                continue;
                            }
                            let view = owner.clone();
                            submenu = submenu.item(
                                PopupMenuItem::new(title)
                                    .checked(value.is_some() && value == selected)
                                    .on_click(move |_, w, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.focus.focus(w, cx);
                                            if this
                                                .engine
                                                .library_store()
                                                .set_category(id, all, value)
                                                .is_err()
                                            {
                                                w.push_notification(
                                                    Notification::new()
                                                        .message("Couldn’t change this category."),
                                                    cx,
                                                );
                                                return;
                                            }
                                            this.panel.invalidate(None);
                                            if let Some(current) = this
                                                .player
                                                .id()
                                                .and_then(|i| this.engine.episode(i))
                                            {
                                                this.player.current = Some(current);
                                            }
                                            this.reload_episodes();
                                            this.engine.library_changed();
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                    }
                    submenu
                });
                menu = menu.item(action("Track details", I::AudioLines, Self::details));
            }
            if !queue && in_playlist {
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
            let local = status.local
                && e.library.pinned
                && e.library.file_stamp.is_some()
                && (e.library.stored || status.peer_online);
            let sole = status.local && !e.library.stored && !e.on_device();
            if status.can_download() || local || phone || sole {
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
                if manage_phone {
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
                        |this, _, _, cx| this.preferences(crate::settings::Page::Phone, cx),
                    ));
                }
            }
            menu
        }
    }

    pub(crate) fn details(&mut self, e: Episode, window: &mut Window, cx: &mut Context<Self>) {
        let location = self.player.catalog.availability(&e);
        let mut copies = Vec::new();
        if location.local {
            copies.push("This computer");
        }
        if e.on_device() {
            copies.push(if location.peer_online {
                "Phone"
            } else {
                "Phone (offline)"
            });
        }
        if e.library.stored {
            copies.push("Heim");
        }
        let category = ["Music", "Podcasts", "Audiobooks"][e.audio_category() as usize];
        let origin = if e.library.track_override.is_some() {
            "Track setting"
        } else if e.library.artist_override.is_some() {
            "Artist setting"
        } else {
            "Original"
        };
        let mut fields = vec![("Category", format!("{category} · {origin}"))];
        if let Some(s) = e.duration_secs {
            fields.push(("Duration", crate::library::time(s as u64 * 1000)));
        }
        if let Some(bytes) = e.size_bytes {
            fields.push(("Size", lytt_core::naming::format_bytes(bytes)));
        }
        fields.push((
            "Copies",
            if copies.is_empty() {
                "Source offline".into()
            } else {
                copies.join(" · ")
            },
        ));
        if e.resume_ms() > 0 {
            fields.push(("Resume at", crate::library::time(e.resume_ms())));
        }
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let view = weak.clone();
            let id = e.id;
            let mut info = v_flex().gap_3().child(
                h_flex()
                    .gap_3()
                    .child(crate::sidebar::cover(
                        e.image_path.as_deref(),
                        &e.title,
                        60.,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(e.title.clone()),
                            )
                            .child(div().text_sm().text_color(muted).child(e.by().to_owned())),
                    ),
            );
            for (key, value) in &fields {
                info = info.child(
                    h_flex()
                        .gap_4()
                        .text_sm()
                        .child(div().w(px(88.)).text_color(muted).child(*key))
                        .child(value.clone()),
                );
            }
            if !lytt_core::library::artist_key(e.by()).is_empty() {
                info = info.child(
                    h_flex().child(
                        Button::new("artist-details")
                            .cursor_pointer()
                            .small()
                            .label("Go to artist")
                            .on_click(move |_, w, cx| {
                                w.close_dialog(cx);
                                let _ = view
                                    .update(cx, |this, cx| this.select(Selection::Artist(id), cx));
                            }),
                    ),
                );
            }
            dialog.title("Track details").w(px(432.)).child(info)
        });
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
