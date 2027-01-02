//! Storage choices are read on the target player. A disconnected device cannot
//! queue a write for whichever player happens to connect later.
use crate::{
    app::Lytt,
    icons::{LyttIcon as I, icon},
    settings::{row, section, setting_switch},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::Button,
    menu::{DropdownMenu, PopupMenuItem},
    notification::{Notification, NotificationType},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_sync::{
    StoragePlan,
    storage::{LIMIT_MB, quota_bytes, quota_key},
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct StorageView {
    counts: Option<(usize, usize, usize)>,
    mine: Option<StoragePlan>,
    pub phone: Option<StoragePlan>,
    last: Option<Instant>,
    pub retry: Option<Instant>,
    reading: bool,
    saving: bool,
    generation: u64,
}
impl Lytt {
    pub(crate) fn remove_copies(
        &mut self,
        id: lytt_core::EpisodeId,
        here: bool,
        phone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(episode) = self.engine.episode(id) else {
            return;
        };
        let Some(hash) = episode.library.audio_id.clone() else {
            return;
        };
        let plan = self.storage.phone.clone();
        let weak = cx.entity().downgrade();
        let message = match (here, phone) {
            (true, true) => {
                "Remove the downloads on this computer and the phone? The Heim backup stays available."
            }
            (true, false) => {
                "Remove only the download on this computer? This track will be skipped by automatic downloads."
            }
            _ => {
                "Remove only the Lytt download on the phone? Original files and the Heim backup stay in place."
            }
        };
        crate::dialogs::confirm(
            window,
            cx,
            "Remove download?",
            episode.title,
            message,
            crate::dialogs::Confirmation::Remove("Remove"),
            move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if here && this.player.id() == Some(id) {
                        let note = Notification::new()
                            .message("Switch tracks before removing the current download.");
                        window.push_notification(note, cx);
                        return;
                    }
                    let catalog = this.player.catalog.clone();
                    let plan = plan.clone();
                    let hash = hash.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let result = cx.background_executor().spawn(async move {
                            catalog.remove_copies(id, &hash, here, phone, plan.as_ref())
                        }).await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            let note = if result.is_ok() {
                                Notification::new().message("Downloads updated")
                            } else {
                                Notification::new().with_type(NotificationType::Error)
                                    .message("Couldn’t complete removal. Check other copies, playback and phone access.")
                            };
                            window.push_notification(note, cx);
                            this.reload_episodes();
                            cx.notify();
                        });
                    }).detach();
                });
            },
        );
    }

    pub(crate) fn poll_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let peer = self.sync_status.active_peer_id.clone();
        if self
            .storage
            .phone
            .as_ref()
            .is_some_and(|p| Some(&p.device) != peer.as_ref())
        {
            self.storage.phone = None;
            cx.notify();
        }
        if self.storage.saving
            || self.storage.reading
            || self
                .storage
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(4))
        {
            return;
        }
        self.storage.last = Some(Instant::now());
        self.storage.reading = true;
        let version = self.storage.generation;
        let connected = peer.is_some();
        let node = self.sync_node.clone();
        let catalog = self.player.catalog.clone();
        let rt = self.sync_rt.clone();
        let idle = self.downloading.is_empty()
            && self
                .storage
                .retry
                .is_none_or(|v| v.elapsed() > Duration::from_secs(90));
        cx.spawn_in(window, async move |this, cx| {
            let (local, remote, candidate, counts) = cx
                .background_executor()
                .spawn(async move {
                    let remote = connected
                        .then(|| rt.block_on(node.peer_storage(None)).ok())
                        .flatten();
                    let local = node.storage_plan(false).ok();
                    let candidate = local
                        .as_ref()
                        .filter(|_| idle)
                        .and_then(|p| catalog.automatic_candidate(p).ok().flatten());
                    let counts = catalog.engine.library_store().backup_counts().ok();
                    (local, remote, candidate, counts)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.storage.reading = false;
                if version != this.storage.generation || this.sync_status.active_peer_id != peer {
                    return;
                }
                let start_backup = local.as_ref().is_some_and(|next| next.backup_all)
                    && this
                        .storage
                        .mine
                        .as_ref()
                        .is_some_and(|old| !old.backup_all);
                if start_backup {
                    this.audio_panel.update(cx, |panel, cx| panel.start(cx));
                }
                if this.storage.mine != local
                    || this.storage.phone != remote
                    || this.storage.counts != counts
                {
                    this.storage.counts = counts;
                    this.storage.mine = local;
                    this.storage.phone = remote;
                    cx.notify();
                }
                if let Some(episode) = candidate
                    && this.downloading.is_empty()
                    && let Some(plan) = &this.storage.mine
                {
                    this.start_download(episode, Some(plan.revision), window, cx);
                }
            });
        })
        .detach();
    }

    fn write_storage(
        &mut self,
        remote: bool,
        plan: StoragePlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.storage.saving {
            return;
        }
        self.storage.saving = true;
        self.storage.generation += 1;
        let node = self.sync_node.clone();
        let rt = self.sync_rt.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if remote {
                        rt.block_on(node.peer_storage(Some(plan)))
                    } else {
                        node.set_storage(&plan)
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.storage.saving = false;
                this.storage.last = None;
                this.storage.retry = None;
                match result {
                    Ok(saved) if !remote => {
                        if saved.backup_all
                            && this.storage.mine.as_ref().is_none_or(|p| !p.backup_all)
                        {
                            this.audio_panel.update(cx, |panel, cx| panel.start(cx));
                        }
                        this.storage.mine = Some(saved);
                    }
                    Ok(saved)
                        if this.sync_status.active_peer_id.as_ref() == Some(&saved.device) =>
                    {
                        this.storage.phone = Some(saved)
                    }
                    _ => window.push_notification(
                        Notification::new()
                            .message("Couldn’t save. Check the latest settings and connection.")
                            .with_type(NotificationType::Error),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change_plan(
        &mut self,
        remote: bool,
        old: &StoragePlan,
        new: StoragePlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = if remote { "phone" } else { "computer" };
        let message = if new.manageable && !old.manageable {
            Some("Let this paired phone change automatic downloads, the limit and automatic Heim backup on this computer. It cannot approve new Heim access.".to_owned())
        } else if new.backup_all && !old.backup_all {
            Some(format!(
                "Back up all local audio on the {target}, including tags and artwork, when Heim audio is enabled. Check free space in Heim first."
            ))
        } else if new.automatic && !old.automatic {
            Some(format!(
                "Save available tracks on the {target} up to {}. Existing files and manually removed downloads are left alone.",
                limit(new.limit_mib)
            ))
        } else {
            None
        };
        if let Some(note) = message {
            let weak = cx.entity().downgrade();
            crate::dialogs::confirm(
                window,
                cx,
                "Change storage settings?",
                if remote { "Phone" } else { "This computer" },
                note,
                crate::dialogs::Confirmation::Allow,
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.write_storage(remote, new.clone(), window, cx)
                    });
                },
            );
        } else {
            self.write_storage(remote, new, window, cx);
        }
    }

    pub(crate) fn heim_backups(&self, cx: &Context<Self>) -> AnyElement {
        let enabled = self.player.catalog.home.enabled();
        let status = match self.storage.counts {
            Some((stored, local, covered)) if stored > 0 || enabled => {
                let tracks = crate::format::count(stored, "track", "tracks");
                let coverage = if local == 0 {
                    String::new()
                } else {
                    format!(" · {covered} of {local} from this computer")
                };
                let suffix = if self.player.catalog.online() {
                    ""
                } else {
                    " · Last known"
                };
                format!("{tracks} on Heim{coverage}{suffix}")
            }
            _ if !enabled => "Connect Heim to keep an encrypted copy of your library.".into(),
            _ => "Checking audio backups…".into(),
        };
        let mut panel = section("Heim", cx).child(
            div()
                .pt_3()
                .pb_1()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(status),
        );
        for (from, plan, remote) in [
            ("Back up this computer", self.storage.mine.as_ref(), false),
            ("Back up this phone", self.storage.phone.as_ref(), true),
        ] {
            let Some(plan) = plan else {
                continue;
            };
            if !remote && !enabled && !plan.backup_all {
                continue;
            }
            let old = plan.clone();
            let lock = remote && !old.manageable;
            if lock {
                let state = div()
                    .text_sm()
                    .child(if old.backup_all { "On" } else { "Off" });
                panel = panel.child(row(
                    from,
                    "Read only. Turn on Allow computer changes in Lytt → Settings → This phone.",
                    state.into_any_element(),
                    false,
                    cx,
                ));
                continue;
            }
            let detail = if remote {
                "Phone audio backs up on Wi-Fi when the phone has audio access."
            } else if !enabled {
                "Waiting for audio access below."
            } else {
                "Automatically include imports and new downloads."
            };
            let control = setting_switch(
                ("backup-source", usize::from(remote)),
                from,
                old.backup_all,
                cx,
            )
            .disabled(self.storage.saving)
            .on_click(cx.listener(move |this, _, w, cx| {
                let mut next = old.clone();
                next.backup_all = !old.backup_all;
                this.change_plan(remote, &old, next, w, cx);
            }));
            panel = panel.child(row(from, detail, control.into_any_element(), false, cx));
        }
        panel.into_any_element()
    }

    pub(crate) fn render_storage(&self, remote: bool, cx: &Context<Self>) -> AnyElement {
        let mut group = section("Offline listening", cx);
        let Some(plan) = (if remote {
            &self.storage.phone
        } else {
            &self.storage.mine
        }) else {
            return group
                .child(
                    div()
                        .pt_2()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if remote {
                            "Waiting for storage settings from the phone…"
                        } else {
                            "Reading settings…"
                        }),
                )
                .into_any_element();
        };
        let locked = self.storage.saving || (remote && !plan.manageable);
        let switch = |id, on, edit: fn(&mut StoragePlan, bool)| {
            if remote && !plan.manageable {
                return div()
                    .text_sm()
                    .child(if on { "On" } else { "Off" })
                    .into_any_element();
            }
            let old = plan.clone();
            let label = if id == "auto-save" {
                "Download automatically"
            } else {
                "Allow phone changes"
            };
            setting_switch((id, usize::from(remote)), label, on, cx)
                .disabled(locked)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = old.clone();
                    edit(&mut next, !on);
                    this.change_plan(remote, &old, next, window, cx);
                }))
                .into_any_element()
        };
        if remote && !plan.manageable {
            let hint = "Read only. Turn on Allow computer changes in Lytt → Settings → This phone.";
            group = group.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint),
            );
        }
        let old = plan.clone();
        let weak = cx.weak_entity();
        let choose = Button::new(("limit", usize::from(remote)))
            .small()
            .w(px(118.))
            .label(limit(plan.limit_mib))
            .icon(icon(I::Down))
            .disabled(locked)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                menu = menu.max_h(px(320.)).scrollable(true);
                for mb in LIMIT_MB {
                    let key = quota_key(mb);
                    let old = old.clone();
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(limit(key))
                            .checked(old.limit_mib == key)
                            .on_click(move |_, w, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    let mut next = old.clone();
                                    next.limit_mib = key;
                                    this.change_plan(remote, &old, next, w, cx);
                                });
                            }),
                    );
                }
                menu
            });
        group = group
            .child(row(
                "Download automatically",
                if remote {
                    "Save tracks on Wi-Fi while Lytt is open on the phone."
                } else {
                    "Save available tracks for offline playback while Lytt is open."
                },
                switch("auto-save", plan.automatic, |p, on| p.automatic = on),
                false,
                cx,
            ))
            .child(row(
                "Download limit",
                if remote {
                    "Counts Lytt downloads only. Lowering it keeps existing files."
                } else {
                    "Counts local library files. Lowering it keeps existing files."
                },
                choose.into_any_element(),
                false,
                cx,
            ))
            .when(
                !remote && (self.sync_status.active_peer_id.is_some() || plan.manageable),
                |group| {
                    group.child(row(
                        "Allow phone changes",
                        "Let this paired phone edit storage settings on this computer.",
                        switch("share-storage", plan.manageable, |p, on| p.manageable = on),
                        false,
                        cx,
                    ))
                },
            );
        group.into_any_element()
    }
}
fn limit(key: u32) -> String {
    let bytes = quota_bytes(key);
    if bytes < 1_000_000_000 {
        format!("{} MB", bytes / 1_000_000)
    } else if bytes.is_multiple_of(1_000_000_000) {
        format!("{} GB", bytes / 1_000_000_000)
    } else {
        format!("{:.2} GB", bytes as f64 / 1e9)
    }
}
