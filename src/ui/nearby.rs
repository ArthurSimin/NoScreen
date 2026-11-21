use std::time::Duration;

use gpui::{Context, Div, Window, div, prelude::*, rgb};
use noscreen::{
    discovery::Nearby,
    viewer::{Event, Preferences, Viewer},
    wire::Pairing,
};

use super::{ACCENT, EDGE, MUTED, TEXT, col, label, option, panel, section_title};

pub struct ReceiverPanel {
    nearby: Option<Nearby>,
    own_identity: Option<[u8; 32]>,
    preferences: Preferences,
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
        self.viewer = Some(Viewer::start(pairing));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let idle = self.viewer.is_none();
        let rows: Vec<_> = self.nearby.iter().flat_map(Nearby::computers)
            .filter(|computer| Some(computer.fingerprint) != self.own_identity)
            .map(|computer| {
                let pairing = self.preferences.preferred.filter(|link| link.fingerprint == computer.fingerprint);
                let endpoint = computer.endpoint;
                let fingerprint = computer.fingerprint;
                div().flex().items_center().justify_between().gap_3().border_b_1().border_color(rgb(EDGE)).py_2()
                    .child(col().child(label(computer.name.clone(), 15., TEXT))
                        .child(label(computer.endpoint.to_string(), 12., MUTED)))
                    .child(Self::button(if pairing.is_some() { "connect-pc" } else { "pair-pc" },
                        if pairing.is_some() { "Connect" } else { "Pair from clipboard" }, pairing.is_some(), 15)
                        .id(gpui::SharedString::from(format!("nearby-{}", computer.endpoint)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let link = pairing.or_else(|| cx.read_from_clipboard().and_then(|item| item.text())
                                .and_then(|value| value.parse::<Pairing>().ok())
                                .filter(|link| link.fingerprint == fingerprint));
                            if let Some(link) = link {
                                view.connect(link.at(endpoint));
                            } else {
                                view.error = Some("Copy this PC’s pairing link from its NoScreen sharing window first.".into());
                            }
                            cx.notify();
                        })))
            }).collect();

        panel()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                col()
                    .gap_1()
                    .child(section_title("Nearby PCs"))
                    .child(label(
                        "Computers sharing with NoScreen over Wi-Fi appear automatically.",
                        13.,
                        MUTED,
                    )),
            )
            .when(rows.is_empty(), |content| {
                content.child(label("Searching your local network…", 13., MUTED))
            })
            .children(rows)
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
                                            "Copy a NoScreen pairing link from the host first."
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
                            view.auto_attempted = false;
                            view.save();
                            cx.notify();
                        })),
                    )
                    .when(self.preferences.preferred.is_some() && idle, |row| {
                        row.child(
                            Self::button("forget-pc", "Forget preferred PC", false, 18).on_click(
                                cx.listener(|view, _, _, cx| {
                                    view.preferences.preferred = None;
                                    view.save();
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .when(!idle, |row| {
                        row.child(Self::button("stop-pc", "Disconnect", false, 19).on_click(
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
