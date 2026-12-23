//! `terminal`: watching, typing, marking text, and checking typed lines.

use crate::runtime::bindings::hexa::plugin::terminal;
use crate::runtime::{Effect, State};
use crate::{
    HIGHLIGHTS_MAX, Highlight, HighlightColor, Line, LineAnswer, Permission, SessionKind,
    check_line, highlight_regex,
};

impl terminal::Host for State {
    fn watch(&mut self, session: u64) -> Result<u32, String> {
        self.traced("terminal.watch", format!("session {session}"), |this| {
            this.allowed(Permission::TerminalRead)?;
            this.open_session(session)?;
            let request = this.next_request();
            this.effects.push(Effect::Watch { request, session });
            Ok(request)
        })
    }

    fn unwatch(&mut self, session: u64) {
        self.note("terminal.unwatch", format!("session {session}"));
        if self.allowed(Permission::TerminalRead).is_ok() {
            self.effects.push(Effect::Unwatch { session });
        }
    }

    fn send_password(&mut self, session: u64) -> Result<u32, String> {
        self.traced(
            "terminal.send-password",
            format!("session {session}"),
            |this| {
                this.allowed(Permission::TerminalPassword)?;
                // Only a remote login has a saved password to type.
                let kind = this.open_session(session)?.kind;
                if !matches!(kind, SessionKind::Ssh | SessionKind::Telnet) {
                    return Err(
                        "send-password is only available for SSH and Telnet sessions".into(),
                    );
                }
                let request = this.next_request();
                this.effects.push(Effect::SendPassword { request, session });
                Ok(request)
            },
        )
    }

    fn send_input(&mut self, session: u64, text: String) -> Result<u32, String> {
        let detail = format!("session {session} ({} bytes)", text.len());
        self.traced("terminal.send-input", detail, |this| {
            this.allowed(Permission::TerminalWrite)?;
            if text.len() > INPUT_MAX {
                return Err("at most 64 KB of input per call".into());
            }
            this.open_session(session)?;
            let request = this.next_request();
            this.effects.push(Effect::SendInput {
                request,
                session,
                text,
            });
            Ok(request)
        })
    }

    fn set_highlights(&mut self, rules: Vec<terminal::Highlight>) -> Result<(), String> {
        let detail = format!("{} rules", rules.len());
        self.traced("terminal.set-highlights", detail, |this| {
            this.allowed(Permission::TerminalHighlight)?;
            if rules.len() > HIGHLIGHTS_MAX {
                return Err(format!("at most {HIGHLIGHTS_MAX} highlights"));
            }
            let rules = rules
                .into_iter()
                .map(|r| {
                    Ok(Highlight {
                        regex: highlight_regex(&r.pattern)?,
                        color: match r.color {
                            terminal::HighlightColor::Red => HighlightColor::Red,
                            terminal::HighlightColor::Yellow => HighlightColor::Yellow,
                            terminal::HighlightColor::Green => HighlightColor::Green,
                            terminal::HighlightColor::Blue => HighlightColor::Blue,
                            terminal::HighlightColor::Magenta => HighlightColor::Magenta,
                            terminal::HighlightColor::Cyan => HighlightColor::Cyan,
                        },
                        bold: r.bold,
                        underline: r.underline,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            this.effects.push(Effect::Highlights(rules));
            Ok(())
        })
    }

    fn intercept(&mut self, session: u64) -> Result<u32, String> {
        self.traced("terminal.intercept", format!("session {session}"), |this| {
            this.allowed(Permission::TerminalIntercept)?;
            this.open_session(session)?;
            let request = this.next_request();
            this.effects.push(Effect::Intercept { request, session });
            Ok(request)
        })
    }

    fn stop_intercept(&mut self, session: u64) {
        self.note("terminal.stop-intercept", format!("session {session}"));
        if self.allowed(Permission::TerminalIntercept).is_ok() {
            self.effects.push(Effect::StopIntercept { session });
        }
    }

    fn answer_line(&mut self, id: u32, answer: terminal::LineAnswer) -> Result<(), String> {
        let (name, answer) = match answer {
            terminal::LineAnswer::Send => ("send", LineAnswer::Send),
            terminal::LineAnswer::Replace(text) => ("replace", LineAnswer::Replace(text)),
            terminal::LineAnswer::Drop => ("drop", LineAnswer::Drop),
            terminal::LineAnswer::Hold => ("hold", LineAnswer::Hold),
        };
        self.traced("terminal.answer-line", format!("{id}: {name}"), |this| {
            this.allowed(Permission::TerminalIntercept)?;
            if let LineAnswer::Replace(text) = &answer {
                check_line(text)?;
            }
            let known = if answer == LineAnswer::Hold {
                this.lines.contains(&id)
            } else {
                this.lines.remove(&id)
            };
            if !known {
                return Err(format!("line {id} is already answered"));
            }
            this.effects.push(Effect::AnswerLine { id, answer });
            Ok(())
        })
    }

    fn suggest(&mut self, session: u64, text: Option<String>) -> Result<(), String> {
        self.traced("terminal.suggest", format!("session {session}"), |this| {
            this.allowed(Permission::TerminalIntercept)?;
            this.open_session(session)?;
            if let Some(text) = &text {
                check_line(text)?;
            }
            let text = text.filter(|t| !t.is_empty());
            this.effects.push(Effect::Suggest { session, text });
            Ok(())
        })
    }
}

/// Most bytes one `terminal.send-input` may type.
pub(super) const INPUT_MAX: usize = 64 * 1024;

pub(crate) fn line(l: Line) -> terminal::Line {
    terminal::Line {
        session: l.session,
        text: l.text,
        input: l.input,
    }
}
