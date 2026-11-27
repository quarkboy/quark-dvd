//! Source-mapped execution with optional project navigation.
use crate::debug_navigation::{Landing, Listing, Navigation};
use quark_json::{JsonValue, JsonWriter};
use quark_spec::vm::VmCommand;
use quark_vm::isa::decode;
use quark_vm::registers::{InstructionFlow, Registers};
use quark_vm::sim::MAX_VM_STEPS;
use std::collections::BTreeMap;

use crate::vm::mapped_commands;

#[derive(Debug)]
pub(crate) struct SourceDebug {
    code: Vec<(usize, VmCommand)>,
    nav: Option<Navigation>,
    listing: Option<Listing>,
    buttons: Vec<u8>,
    media: bool,
    regs: Registers,
    pc: usize,
    steps: usize,
    pub revision: usize,
    at_breakpoint: bool,
    ended: bool,
    reason: String,
}

struct Event {
    script: String,
    line: usize,
    instruction: String,
    comparison: String,
    outcome: String,
    changes: Vec<(String, u16, u16)>,
}

impl SourceDebug {
    pub fn start(
        source: &str,
        domain: &str,
        button: bool,
        mut regs: Registers,
        initial: &JsonValue,
    ) -> Result<Self, String> {
        let code = mapped_commands(source, domain, button).map_err(|e| e.to_string())?;
        Self::override_registers(&mut regs, initial)?;
        Ok(Self::new(code, regs))
    }

    fn new(code: Vec<(usize, VmCommand)>, regs: Registers) -> Self {
        let ended = code.is_empty();
        Self {
            code,
            regs,
            nav: None,
            listing: None,
            buttons: Vec::new(),
            media: false,
            pc: 0,
            steps: 0,
            revision: 0,
            at_breakpoint: false,
            ended,
            reason: if ended { "End of script" } else { "Ready" }.into(),
        }
    }

    pub fn from_player(
        project: quark_project::QuarkProject,
        player: &quark_vm::sim::VmSimulator,
    ) -> Result<Self, String> {
        let (nav, listing) = Navigation::highlighted(project, player)?;
        let mut run = Self::new(Vec::new(), player.registers.clone());
        run.nav = Some(nav);
        run.arrive(Landing::Script(listing))?;
        Ok(run)
    }

    fn override_registers(regs: &mut Registers, initial: &JsonValue) -> Result<(), String> {
        for (name, value) in initial.as_object().ok_or("Invalid initial registers")? {
            let idx = name
                .get(1..)
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or("Invalid register")?;
            let dest = if name.starts_with('g') {
                regs.gprm.get_mut(idx)
            } else if name.starts_with('s') {
                regs.sprm.get_mut(idx)
            } else {
                None
            };
            *dest.ok_or("Unknown register")? = value
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .ok_or("Register values must be 0–65535")?;
        }
        Ok(())
    }
    pub fn follow(
        &mut self,
        project: quark_project::QuarkProject,
        key: &str,
        draft: &str,
        initial: &JsonValue,
        seed_address: bool,
    ) -> Result<(), String> {
        let (nav, listing) = Navigation::start(project, key, draft)?;
        if seed_address {
            nav.seed_address(&mut self.regs);
        }
        Self::override_registers(&mut self.regs, initial)?;
        self.nav = Some(nav);
        self.arrive(Landing::Script(listing))
    }

    fn arrive(&mut self, mut landing: Landing) -> Result<(), String> {
        self.media = false;
        self.buttons.clear();
        self.at_breakpoint = false;
        for _ in 0..64 {
            match landing {
                Landing::Script(listing) => {
                    self.code = mapped_commands(&listing.source, listing.domain, listing.button)
                        .map_err(|e| format!("{}: {e}", listing.label))?;
                    self.pc = 0;
                    self.reason = format!("Entered {}", listing.label);
                    self.listing = Some(listing);
                    self.ended = false;
                    if !self.code.is_empty() {
                        return Ok(());
                    }
                    landing = self.nav.as_mut().unwrap().finish(&mut self.regs)?;
                }
                Landing::Media(reason) => {
                    self.media = true;
                    self.ended = false;
                    self.reason = reason;
                    return Ok(());
                }
                Landing::Menu(reason, buttons) => {
                    self.media = true;
                    self.buttons = buttons;
                    self.reason = reason;
                    self.ended = false;
                    return Ok(());
                }
                Landing::Stop(reason) => {
                    self.reason = reason;
                    self.ended = true;
                    return Ok(());
                }
            }
        }
        Err("Navigation cycle through empty scripts".into())
    }

    pub fn finish_cell(&mut self, expected: usize) -> Result<String, String> {
        if !self.media || self.steps != expected {
            return Err("Playback position changed".into());
        }
        let l = self
            .nav
            .as_mut()
            .ok_or("No project navigation")?
            .finish_cell(&mut self.regs)?;
        Ok(self.land_after_input(l))
    }
    pub fn activate(&mut self, button: u8, expected: usize) -> Result<String, String> {
        if expected != self.steps || !self.buttons.contains(&button) {
            return Err("Button is unavailable at this execution position".into());
        }
        let landing = self
            .nav
            .as_mut()
            .ok_or("No project navigation")?
            .activate(button, &mut self.regs)?;
        Ok(self.land_after_input(landing))
    }

    fn land_after_input(&mut self, l: Landing) -> String {
        if let Err(error) = self.arrive(l) {
            self.ended = true;
            self.media = false;
            self.buttons.clear();
            self.reason = format!("Navigation stopped: {error}");
        }
        self.revision += 1;
        self.ready()
    }

    pub fn ready(&self) -> String {
        self.snapshot(&[])
    }

    pub fn advance(
        &mut self,
        single: bool,
        breakpoints: &[usize],
        expected: usize,
    ) -> Result<String, String> {
        self.run(single, breakpoints, &BTreeMap::new(), expected)
    }

    pub fn run(
        &mut self,
        single: bool,
        local: &[usize],
        points: &BTreeMap<String, Vec<usize>>,
        expected: usize,
    ) -> Result<String, String> {
        if expected != self.steps {
            return Err("The execution position changed. Restart the script.".into());
        }
        let mut events = Vec::new();
        let skip_current = std::mem::take(&mut self.at_breakpoint);
        while !self.ended && !self.media && self.buttons.is_empty() {
            let breakpoints = self
                .listing
                .as_ref()
                .map_or(local, |s| points.get(&s.key).map_or(&[][..], Vec::as_slice));
            let (line, word) = self.code[self.pc];
            let resuming = events.is_empty() && skip_current;
            if !single && !resuming && breakpoints.contains(&line) {
                self.at_breakpoint = true;
                self.reason = format!("Breakpoint at line {line}");
                break;
            }
            if self.nav.is_some() && events.len() >= MAX_VM_STEPS {
                self.reason =
                    format!("Paused after {MAX_VM_STEPS} instructions. Continue to run further.");
                break;
            }
            if self.nav.is_none() && self.steps >= MAX_VM_STEPS {
                self.reason = format!("Stopped at the {MAX_VM_STEPS}-instruction limit");
                self.ended = true;
                break;
            }
            let inst = match decode(word) {
                Ok(inst) => inst,
                Err(e) => {
                    self.reason = format!("Line {line}: {e}");
                    self.ended = true;
                    break;
                }
            };
            let old_g = self.regs.gprm;
            let old_s = self.regs.sprm;
            let (flow, test) = self.regs.execute(inst);
            let comparison = test.map_or_else(String::new, |c| {
                format!(
                    "{} ({}) {} {} ({}) → {}",
                    c.condition.lhs, c.left, c.condition.op, c.condition.rhs, c.right, c.passed
                )
            });
            self.steps += 1;
            self.pc += 1;
            let script = self
                .listing
                .as_ref()
                .map_or_else(String::new, |l| l.label.clone());
            let mut navigated = false;
            let mut outcome = match flow {
                InstructionFlow::Jump(_) | InstructionFlow::Link(_) if self.nav.is_some() => {
                    navigated = true;
                    match self
                        .nav
                        .as_mut()
                        .unwrap()
                        .transfer(flow, &mut self.regs)
                        .and_then(|l| self.arrive(l))
                    {
                        Ok(()) => self.reason.clone(),
                        Err(e) => {
                            self.ended = true;
                            self.reason = format!("Navigation stopped: {e}");
                            self.reason.clone()
                        }
                    }
                }
                InstructionFlow::Next if test.is_some_and(|c| !c.passed) => "Skipped".into(),
                InstructionFlow::Next => "Executed".into(),
                InstructionFlow::Goto(n) => {
                    self.pc = usize::from(n.saturating_sub(1));
                    self.code.get(self.pc).map_or_else(
                        || "End of script".into(),
                        |(dest, _)| format!("Go to line {dest}"),
                    )
                }
                InstructionFlow::Break => {
                    self.ended = true;
                    "Break".into()
                }
                InstructionFlow::Jump(op) => {
                    self.ended = true;
                    format!("Transfer: {op}")
                }
                InstructionFlow::Link(link) => {
                    self.ended = true;
                    format!("Transfer: {link}")
                }
            };
            if !navigated {
                if self.nav.is_some()
                    && (matches!(flow, InstructionFlow::Break) || self.pc >= self.code.len())
                {
                    let result = self
                        .nav
                        .as_mut()
                        .unwrap()
                        .finish(&mut self.regs)
                        .and_then(|l| self.arrive(l));
                    if let Err(e) = result {
                        self.ended = true;
                        self.reason = format!("Navigation stopped: {e}");
                    }
                    outcome = format!("{outcome} · {}", self.reason);
                } else if self.ended {
                    self.reason.clone_from(&outcome);
                } else if self.pc >= self.code.len() {
                    self.ended = true;
                    self.reason = "End of script".into();
                } else {
                    self.reason = format!("Paused before line {}", self.code[self.pc].0);
                }
            }
            let mut changes = Vec::new();
            for (prefix, old, new) in [
                ('g', old_g.as_slice(), self.regs.gprm.as_slice()),
                ('s', old_s.as_slice(), self.regs.sprm.as_slice()),
            ] {
                for (i, (&before, &after)) in old.iter().zip(new).enumerate() {
                    if before != after {
                        changes.push((format!("{prefix}{i}"), before, after));
                    }
                }
            }
            events.push(Event {
                script,
                line,
                instruction: inst.to_string(),
                comparison,
                outcome,
                changes,
            });
            if single {
                break;
            }
        }
        self.revision += 1;
        Ok(self.snapshot(&events))
    }

    fn snapshot(&self, events: &[Event]) -> String {
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("steps", self.steps);
            o.field("revision", self.revision);
            o.field("ended", self.ended);
            o.field("reason", &*self.reason);
            o.field("media", self.media);
            o.field("buttons", &self.buttons[..]);
            if let Some(s) = &self.listing {
                o.field_object("listing", |l| {
                    l.field("key", s.key.as_str());
                    if let Some(nav) = &self.nav {
                        l.field("contextKey", nav.context_key().as_str());
                    }
                    l.field("label", s.label.as_str());
                    l.field("source", s.source.as_str());
                    l.field("domain", s.domain);
                    l.field_array("lines", |a| {
                        for &(line, _) in &self.code {
                            a.elem(line);
                        }
                    });
                });
            }
            if !self.ended && !self.media && self.buttons.is_empty() {
                o.field("nextLine", self.code[self.pc].0);
            }
            o.field("gprm", &self.regs.gprm[..]);
            o.field("sprm", &self.regs.sprm[..]);
            o.field_array("events", |a| {
                for e in events {
                    a.elem_object(|row| {
                        row.field("line", e.line);
                        row.field("script", e.script.as_str());
                        row.field("instruction", &*e.instruction);
                        row.field("comparison", &*e.comparison);
                        row.field("outcome", &*e.outcome);
                        row.field_array("changes", |a| {
                            for (name, before, after) in &e.changes {
                                a.elem_object(|c| {
                                    c.field("name", name.as_str());
                                    c.field("before", *before);
                                    c.field("after", *after);
                                });
                            }
                        });
                    });
                }
            });
        });
        w.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quark_json::parse_json;

    // VTS 1, menu PGC 3 entry commands imported from LOVE_HINA_AGAIN.
    const SETUP: &str = "set_hl_btn(1);
g0 = 1;
if (g0 == s1) set_hl_btn(2);
g15 = 0;
if (g0 == s1) g15 += 2;
g0 = 64;
if (g0 == s2) g15 += 1;
if (g15 == 3) link_pgn(4);
if (g15 == 2) link_pgn(3);
if (g15 == 1) link_pgn(2);
link_pgn(1);";

    fn start(source: &str, initial: &str) -> SourceDebug {
        SourceDebug::start(
            source,
            "vtsm",
            false,
            Registers::default(),
            &parse_json(initial).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn love_hina_setup_explains_all_four_programs_and_button_focus() {
        for (audio, subpicture, program, focus) in
            [(0, 0, 1, 1), (0, 64, 2, 1), (1, 0, 3, 2), (1, 64, 4, 2)]
        {
            let mut run = start(SETUP, &format!(r#"{{"s1":{audio},"s2":{subpicture}}}"#));
            let pause = parse_json(&run.advance(false, &[8], 0).unwrap()).unwrap();
            assert_eq!(pause.get_u64("nextLine"), Some(8));
            assert_eq!(pause.get_u64("steps"), Some(7));
            assert_eq!(run.regs.gprm[15], program - 1);
            assert_eq!(run.regs.sprm[8], focus << 10);
            let step = parse_json(&run.advance(true, &[8], 7).unwrap()).unwrap();
            let events = step.get("events").unwrap().as_array().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].get_str("comparison").unwrap(),
                format!("g15 ({}) == 3 (3) → {}", program - 1, program == 4)
            );
            if program < 4 {
                assert_eq!(events[0].get_str("outcome"), Some("Skipped"));
                run.advance(false, &[8], 8).unwrap();
            }
            assert!(run.ended);
            assert_eq!(run.reason, format!("Transfer: LinkPGN {program} (btn=0)"));
        }
    }

    #[test]
    fn resume_passes_a_breakpoint_once_and_stops_on_reentry() {
        let mut run = start("again:\n\ng0 += 1;\ngoto again;", "{}");
        run.advance(false, &[3], 0).unwrap();
        assert_eq!(run.steps, 0);
        assert_eq!(run.reason, "Breakpoint at line 3");
        let lap = parse_json(&run.advance(false, &[3], 0).unwrap()).unwrap();
        assert_eq!(lap.get_u64("nextLine"), Some(3));
        assert_eq!(lap.get_u64("steps"), Some(2));
        let events = lap.get("events").unwrap().as_array().unwrap();
        let change = &events[0].get("changes").unwrap().as_array().unwrap()[0];
        assert_eq!(change.get_str("name"), Some("g0"));
        assert_eq!(
            (change.get_u64("before"), change.get_u64("after")),
            (Some(0), Some(1))
        );
        assert!(run.advance(true, &[], 0).is_err());
        assert_eq!(run.steps, 2);
        run.advance(true, &[3], 2).unwrap();
        assert_eq!(run.regs.gprm[0], 2);
        run.advance(false, &[], 3).unwrap();
        assert_eq!(run.steps, MAX_VM_STEPS);
        assert!(run.ended);
        assert!(run.reason.contains("instruction limit"));
    }

    #[test]
    fn love_hina_return_keeps_watches_and_breakpoints_through_the_play_transition() {
        // A media-free project fixture preserves the shape of the setup Return,
        // main-menu Play, timed transition, VMGM trampoline and title entry.
        let mut project = quark_project::QuarkProject::default();
        let mut setup = project.menus.remove(0);
        setup.id = "setup".into();
        setup.buttons.truncate(1);
        let mut home = setup.clone();
        home.id = "home".into();
        home.pre_script = "g0 = 1;\nif (g6 == g0) set_hl_btn(4);\ng6 = 0;".into();
        home.buttons[0].command = "link_pgcn(3);".into();
        let mut animation = home.clone();
        animation.id = "transition".into();
        animation.buttons.clear();
        animation.video_path = "transition.m2v".into();
        animation.pre_script.clear();
        animation.post_script = "g14 = 1;\ndvd_command(3006000100C00000);".into();
        let mut manager = animation.clone();
        manager.domain = "VMGM".into();
        manager.id = "manager".into();
        manager.pre_script = "jump_tt(3);".into();
        project.menus = vec![setup, home, animation, manager];
        let mut title = project.titles[0].clone();
        title.id = "movie".into();
        title.vts = 2;
        title.pre_script = "g10 = 11;".into();
        project.titles.push(project.titles[0].clone());
        project.titles.push(title);

        let draft = "dvd_command(560400000C000002);"; // SetHL_BTN 3 + LinkPGCN 2
        let initial = r#"{"s1":1,"s2":0,"g15":3}"#;
        let mut run = start(draft, initial);
        run.follow(
            project,
            "button:setup:1",
            draft,
            &parse_json(initial).unwrap(),
            true,
        )
        .unwrap();
        let points = BTreeMap::from([
            ("menu:home:preScript".into(), vec![2]),
            ("menu:manager:preScript".into(), vec![1]),
        ]);
        run.run(false, &[], &points, 0).unwrap();
        assert_eq!(run.steps, 2);
        assert_eq!(run.reason, "Breakpoint at line 2");
        assert_eq!(run.listing.as_ref().unwrap().key, "menu:home:preScript");
        assert_eq!(run.regs.sprm[8], 3 << 10);
        run.run(false, &[], &points, 2).unwrap();
        assert_eq!(run.buttons, vec![1]);
        run.activate(1, run.steps).unwrap();
        run.run(true, &[], &points, run.steps).unwrap();
        assert!(run.media && run.buttons.is_empty());
        run.finish_cell(run.steps).unwrap();
        assert_eq!(
            run.listing.as_ref().unwrap().key,
            "menu:transition:postScript"
        );
        run.run(false, &[], &points, run.steps).unwrap();
        assert_eq!(run.listing.as_ref().unwrap().key, "menu:manager:preScript");
        assert_eq!(run.reason, "Breakpoint at line 1");
        run.run(true, &[], &points, run.steps).unwrap();
        assert_eq!(run.listing.as_ref().unwrap().key, "title:movie:preScript");
        assert_eq!(run.regs.gprm[10], 0);
        run.run(true, &[], &points, run.steps).unwrap();
        assert!(run.media && run.reason.contains("title 3 · chapter 1"));
        assert_eq!(run.regs.sprm[4..8], [3, 1, 1, 1]);
        assert_eq!(
            (run.regs.sprm[1], run.regs.sprm[2], run.regs.gprm[15]),
            (1, 0, 3)
        );
        assert_eq!((run.regs.gprm[10], run.regs.gprm[14]), (11, 1));
    }

    #[test]
    fn returning_to_the_same_pgc_rearms_its_breakpoint() {
        let project = quark_project::QuarkProject::default();
        let key = format!("menu:{}:preScript", project.menus[0].id);
        let source = "g12 += 1;\nif (g12 == 3) link_pgcn(99);\nlink_pgcn(1);";
        let initial = parse_json("{}").unwrap();
        let mut run = start(source, "{}");
        run.follow(project, &key, source, &initial, true).unwrap();
        let points = BTreeMap::from([(key, vec![1])]);
        for count in 0..3 {
            run.run(false, &[], &points, run.steps).unwrap();
            assert_eq!(run.reason, "Breakpoint at line 1");
            assert_eq!(run.regs.gprm[12], count);
        }
        run.run(false, &[], &points, run.steps).unwrap();
        assert!(run.ended && run.reason.contains("Missing menu PGC 99"));
    }

    #[test]
    fn call_and_resume_preserve_the_title_position_and_menu_register_writes() {
        let mut project = quark_project::QuarkProject::default();
        project.menus[0].pre_script = "g12 = 42;\nrsm;".into();
        let key = format!("title:{}:preScript", project.titles[0].id);
        let draft = "call_ss_vtsm(3, 1);";
        let mut run = SourceDebug::start(
            draft,
            "vtst",
            false,
            Registers::default(),
            &parse_json("{}").unwrap(),
        )
        .unwrap();
        run.follow(project, &key, draft, &parse_json("{}").unwrap(), true)
            .unwrap();
        run.run(false, &[], &BTreeMap::new(), 0).unwrap();
        assert!(
            run.reason
                .contains("title 1 · chapter 1 · program 1 · cell 1"),
            "{}",
            run.reason
        );
        assert_eq!(run.regs.gprm[12], 42);
    }
}
