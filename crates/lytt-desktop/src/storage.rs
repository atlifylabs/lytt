//! Storage choices are read on the target player. A disconnected device cannot
//! queue a write for whichever player happens to connect later.
use crate::{
    app::Lytt,
    icons::{LyttIcon as I, icon},
    settings::{row, section, setting_switch},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::{Notification, NotificationType},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lytt_sync::{StoragePlan, storage::LIMITS};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct StorageView {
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
            let (local, remote, candidate) = cx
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
                    (local, remote, candidate)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.storage.reading = false;
                if version != this.storage.generation || this.sync_status.active_peer_id != peer {
                    return;
                }
                if this.storage.mine != local || this.storage.phone != remote {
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
                    Ok(saved) if !remote => this.storage.mine = Some(saved),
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

    pub(crate) fn render_storage(&self, cx: &Context<Self>) -> AnyElement {
        let mut panel = v_flex().gap_5();
        for (title, plan, remote) in [
            ("This computer", self.storage.mine.as_ref(), false),
            ("Phone", self.storage.phone.as_ref(), true),
        ] {
            let mut group = section(title, cx);
            let Some(plan) = plan else {
                panel = panel.child(
                    group.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if remote {
                                "Connect the paired phone and open Lytt to see its settings."
                            } else {
                                "Reading settings…"
                            }),
                    ),
                );
                continue;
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
                setting_switch((id, usize::from(remote)), cx)
                    .checked(on)
                    .disabled(locked)
                    .on_click(cx.listener(move |this, on: &bool, window, cx| {
                        let mut next = old.clone();
                        edit(&mut next, *on);
                        this.change_plan(remote, &old, next, window, cx);
                    }))
                    .into_any_element()
            };
            if remote && !plan.manageable {
                let hint = "Read only. Turn on Allow computer changes in Lytt → Settings → Storage on the phone.";
                group = group.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                );
            }
            let i = LIMITS
                .iter()
                .position(|m| *m == plan.limit_mib)
                .unwrap_or(0);
            let step = |name, picture, dir: isize, hint| {
                let old = plan.clone();
                let next = i
                    .checked_add_signed(dir)
                    .and_then(|k| LIMITS.get(k))
                    .copied();
                Button::new((name, usize::from(remote)))
                    .ghost()
                    .small()
                    .icon(icon(picture))
                    .tooltip(hint)
                    .disabled(locked || next.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(mib) = next {
                            let mut changed = old.clone();
                            changed.limit_mib = mib;
                            this.change_plan(remote, &old, changed, window, cx);
                        }
                    }))
            };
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
                    h_flex()
                        .gap_2()
                        .map(|controls| {
                            if remote && !plan.manageable {
                                controls.child(div().text_sm().child(limit(plan.limit_mib)))
                            } else {
                                controls
                                    .child(step("less", I::Minus, -1, "Decrease limit"))
                                    .child(
                                        div().w(px(68.)).text_center().child(limit(plan.limit_mib)),
                                    )
                                    .child(step("more", I::Plus, 1, "Increase limit"))
                            }
                        })
                        .into_any_element(),
                    false,
                    cx,
                ))
                .child(row(
                    "Back up all to Heim",
                    "Back up local files when Heim audio is enabled.",
                    switch("auto-backup", plan.backup_all, |p, on| p.backup_all = on),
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
            panel = panel.child(group);
        }
        panel.into_any_element()
    }
}
fn limit(mib: u32) -> String {
    if mib < 1024 {
        format!("{mib} MiB")
    } else {
        format!("{} GiB", mib / 1024)
    }
}
