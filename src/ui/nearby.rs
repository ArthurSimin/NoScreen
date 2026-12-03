use std::time::Duration;

use gpui::{Context, Div, Pixels, Size, Window, div, prelude::*, px, rgb};
use noscreen::{
    discovery::Nearby,
    viewer::{Event, Preferences, ViewOptions, Viewer},
    wire::{Format, Pairing},
};

use super::{ACCENT, EDGE, MUTED, TEXT, col, label, option, panel, section_title};

fn fit_display(size: Size<Pixels>, scale: f32) -> Option<Format> {
    let width = (size.width / px(1.) * scale).round() as u16;
    let height = (size.height / px(1.) * scale).round() as u16;
    Format::fit_panel(width, height, 60)
        .ok()
        .map(|format| format.oriented(height > width))
}

pub struct ReceiverPanel {
    nearby: Option<Nearby>,
    own_identity: Option<[u8; 32]>,
    preferences: Preferences,
    panel: Format,
    viewer: Option<Viewer>,
    pending_pairing: Option<Pairing>,
    auto_attempted: bool,
    error: Option<String>,
    status: Option<String>,
}

impl ReceiverPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (nearby, error) = match Nearby::browse() {
            Ok(browser) => (Some(browser), None),
            Err(error) => (
                None,
                Some(format!("Local discovery is unavailable: {error}")),
            ),
        };
        cx.spawn(async |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this.update(cx, |view, cx| view.poll(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            nearby,
            own_identity: None,
            preferences: Preferences::load(),
            panel: cx
                .primary_display()
                .and_then(|display| fit_display(display.bounds().size, 1.))
                .unwrap_or_else(|| ViewOptions::default().panel),
            viewer: None,
            pending_pairing: None,
            auto_attempted: false,
            error,
            status: None,
        }
    }

    pub fn exclude(&mut self, fingerprint: [u8; 32], cx: &mut Context<Self>) {
        self.own_identity = Some(fingerprint);
        cx.notify();
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let mut changed = self.nearby.as_mut().is_some_and(Nearby::poll);
        let preferred_on_lan = self.preferences.preferred.and_then(|pairing| {
            self.nearby
                .as_ref()?
                .computers()
                .find(|computer| {
                    computer.fingerprint == pairing.fingerprint
                        && Some(computer.fingerprint) != self.own_identity
                })
                .map(|computer| pairing.at(computer.endpoint))
        });
        if !self.auto_attempted
            && self.preferences.auto_connect
            && let Some(pairing) = preferred_on_lan
        {
            self.connect(pairing);
            changed = true;
        }
        if let Some(viewer) = &self.viewer {
            let events: Vec<_> = viewer.events.try_iter().collect();
            for event in events {
                changed = true;
                match event {
                    Event::Connected(format) => {
                        self.status = Some(format!(
                            "Connected · {} × {} · {} fps",
                            format.width, format.height, format.fps
                        ));
                        if let Some(pairing) = self.pending_pairing.take() {
                            self.preferences.preferred = Some(pairing);
                            self.save();
                        }
                    }
                    Event::Ended(error) => {
                        self.viewer = None;
                        self.pending_pairing = None;
                        self.status = None;
                        self.error = error;
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn connect(&mut self, pairing: Pairing) {
        if self.viewer.is_some() {
            return;
        }
        self.error = None;
        self.auto_attempted = true;
        self.pending_pairing = Some(pairing);
        self.status = Some("Connecting…".into());
        self.viewer = Some(Viewer::start_with_options(
            pairing,
            ViewOptions {
                panel: self.panel,
                fullscreen: self.preferences.fullscreen,
            },
        ));
    }

    fn save(&mut self) {
        if let Err(error) = self.preferences.save() {
            self.error = Some(format!("Could not save connection preferences: {error}"));
        }
    }

    fn button(
        id: &'static str,
        name: &'static str,
        selected: bool,
        tab: isize,
    ) -> gpui::Stateful<Div> {
        option(id, selected, true, tab)
            .flex()
            .items_center()
            .justify_center()
            .h_9()
            .px_3()
            .child(label(name, 13., if selected { ACCENT } else { TEXT }))
    }
}

impl Render for ReceiverPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(format) = window
            .display(cx)
            .and_then(|display| fit_display(display.bounds().size, window.scale_factor()))
        {
            self.panel = format;
        }

        let idle = self.viewer.is_none();
        let rows: Vec<_> = self
            .nearby
            .iter()
            .flat_map(Nearby::computers)
            .filter(|computer| Some(computer.fingerprint) != self.own_identity)
            .map(|computer| {
                let pairing = self
                    .preferences
                    .preferred
                    .filter(|link| link.fingerprint == computer.fingerprint);
                let endpoint = computer.endpoint;
                let fingerprint = computer.fingerprint;
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .py_2()
                    .child(
                        col()
                            .child(label(computer.name.clone(), 15., TEXT))
                            .child(label(endpoint.to_string(), 12., MUTED)),
                    )
                    .when(idle, |row| {
                        row.child(
                            Self::button(
                                "connect-nearby-pc",
                                if pairing.is_some() { "Connect" } else { "Pair from clipboard" },
                                pairing.is_some(),
                                15,
                            )
                            .id(gpui::SharedString::from(format!("nearby-{endpoint}")))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let link = pairing.or_else(|| {
                                    cx.read_from_clipboard()
                                        .and_then(|item| item.text())
                                        .and_then(|text| text.parse::<Pairing>().ok())
                                        .filter(|link| link.fingerprint == fingerprint)
                                });
                                if let Some(link) = link {
                                    view.connect(link.at(endpoint));
                                } else {
                                    view.error = Some(
                                        "Put this PC’s NoScreen pairing link on this computer’s clipboard."
                                            .into(),
                                    );
                                }
                                cx.notify();
                            })),
                        )
                    })
            })
            .collect();

        panel()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                col()
                    .gap_2()
                    .child(section_title("Use this computer as a second screen"))
                    .child(label(
                        "On the Linux PC, open Share in NoScreen and choose Wi-Fi. Pick Extend for a separate display or Mirror to show the same screen, then start the session.",
                        13.,
                        MUTED,
                    ))
                    .child(label(
                        "For the first connection, put the sharing PC’s pairing link on this computer’s clipboard. Choose Pair from clipboard, or use Paste pairing link if the PC doesn’t appear.",
                        13.,
                        MUTED,
                    )),
            )
            .child(
                col()
                    .gap_1()
                    .child(section_title("Nearby sharing PCs"))
                    .when(rows.is_empty(), |content| {
                        content.child(label(
                            if self.nearby.is_some() {
                                "No sharing PCs found yet. Check that both computers are on the same network."
                            } else {
                                "Connect using a pairing link from the sharing PC."
                            },
                            13.,
                            MUTED,
                        ))
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .when(idle, |row| {
                        row.child(
                            Self::button("paste-pair", "Paste pairing link", false, 16).on_click(
                                cx.listener(|view, _, _, cx| {
                                    let link = cx
                                        .read_from_clipboard()
                                        .and_then(|item| item.text())
                                        .and_then(|text| text.parse().ok());
                                    if let Some(link) = link {
                                        view.connect(link);
                                    } else {
                                        view.error = Some(
                                            "Put a NoScreen pairing link from the sharing PC on this computer’s clipboard."
                                                .into(),
                                        );
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        Self::button(
                            "auto-pc",
                            if self.preferences.auto_connect {
                                "Auto-connect on"
                            } else {
                                "Auto-connect off"
                            },
                            self.preferences.auto_connect,
                            17,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.preferences.auto_connect = !view.preferences.auto_connect;
                            view.auto_attempted = view.viewer.is_some();
                            view.save();
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::button(
                            "fullscreen-pc",
                            if self.preferences.fullscreen {
                                "Full screen on connect"
                            } else {
                                "Windowed on connect"
                            },
                            self.preferences.fullscreen,
                            18,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.preferences.fullscreen = !view.preferences.fullscreen;
                            view.save();
                            cx.notify();
                        })),
                    )
                    .when(self.preferences.preferred.is_some() && idle, |row| {
                        row.child(
                            Self::button("forget-pc", "Forget preferred PC", false, 19).on_click(
                                cx.listener(|view, _, _, cx| {
                                    view.preferences.preferred = None;
                                    view.save();
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .when(!idle, |row| {
                        row.child(Self::button("stop-pc", "Disconnect", false, 20).on_click(
                            cx.listener(|view, _, _, cx| {
                                if let Some(connection) = &view.viewer {
                                    connection.stop();
                                }
                                view.status = Some("Disconnecting…".into());
                                cx.notify();
                            }),
                        ))
                    }),
            )
            .when_some(self.status.clone(), |content, status| {
                content.child(label(status, 13., ACCENT))
            })
            .when_some(self.error.clone(), |content, error| {
                content.child(label(error, 13., 0xffa6ab))
            })
    }
}
