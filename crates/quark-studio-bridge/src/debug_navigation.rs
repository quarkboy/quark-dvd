//! Follow project scripts in DVD address space. Only navigation sidecars are read.
use crate::vm::mapped_commands;
use quark_project::{QuarkProject, menu_navigation};
use quark_spec::vm::VmCommand;
use quark_spec::vob::Hli;
use quark_vm::{
    VmDomain,
    isa::{JumpCallOp, LinkOp, LinkSubOp},
    registers::{InstructionFlow, Registers},
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Object {
    First,
    Menu(usize),
    Title(usize),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Entry,
    End,
    Button(u8),
    Cell(u8, VmCommand),
}

#[derive(Debug)]
pub struct Listing {
    pub key: String,
    pub label: String,
    pub source: String,
    pub domain: &'static str,
    pub button: bool,
}
#[derive(Debug)]
pub enum Landing {
    Script(Listing),
    Menu(String, Vec<u8>),
    Stop(String),
    Media(String),
}

#[derive(Debug, Default)]
struct Layout {
    cells: Vec<usize>,
    programs: Vec<usize>,
    chapters: Vec<usize>,
    commands: BTreeMap<usize, (u8, Option<VmCommand>)>,
    sequential: bool,
    next: u16,
    previous: u16,
    up: u16,
    // First active display bank of each physical cell, as in the Studio player.
    banks: BTreeMap<usize, Hli>,
}
impl Layout {
    fn read_cell_commands(&mut self, nav: &quark_ifo::pgc_layout::PgcLayout) {
        self.sequential = nav.pgc.pg_playback_mode == 0
            && nav.pgc.cell_playback.iter().all(|c| c.block_type == 0);
        for (i, c) in nav.pgc.cell_playback.iter().enumerate() {
            if c.cell_cmd_nr == 0 {
                continue;
            }
            // Chapters may split an imported cell. Its end command belongs to the last piece.
            let cell = nav
                .cell_start_gops
                .get(i + 1)
                .map_or(self.cells.len(), |g| self.cells.partition_point(|s| s < g));
            self.commands.insert(
                cell,
                (
                    c.cell_cmd_nr,
                    nav.pgc
                        .commands
                        .cell_commands
                        .get(usize::from(c.cell_cmd_nr) - 1)
                        .copied(),
                ),
            );
        }
    }
}
#[derive(Debug)]
pub struct Navigation {
    project: QuarkProject,
    current: Object,
    slot: Slot,
    cell: usize,
    vts: u8,
    layouts: BTreeMap<Object, Layout>,
    resume: Option<(Object, usize, [u16; 5])>,
}

impl Navigation {
    pub fn highlighted(
        project: QuarkProject,
        player: &quark_vm::sim::VmSimulator,
    ) -> Result<(Self, Listing), String> {
        let quark_vm::sim::PlayerStatus::MenuWaiting { vts_nr, pgcn, .. } = player.status else {
            return Err("The player is not at an interactive menu.".into());
        };
        let button = player.highlighted_button();
        let word = player.highlighted_command().map_err(|e| e.to_string())?;
        let mut nav = Self {
            project,
            current: Object::First,
            slot: Slot::Button(button),
            cell: usize::from(player.current_cell),
            vts: player.current_vts,
            layouts: BTreeMap::new(),
            resume: None,
        };
        nav.current = nav.menu(vts_nr, pgcn, false)?;
        let cell = nav.cell;
        let project_word = nav
            .layout()?
            .banks
            .get(&cell)
            .and_then(|h| h.button_group(0).get(usize::from(button) - 1))
            .map(|b| b.command);
        if project_word != Some(word) {
            return Err(format!(
                "Button {button} in PGC {pgcn}, cell {cell} differs between the project and the playing disc. Open the matching project or boot its latest build."
            ));
        }
        if let Some(saved) = player.resume_state {
            let title = nav
                .project
                .titles
                .iter()
                .enumerate()
                .filter(|(_, t)| t.vts == saved.vts_nr)
                .nth(usize::from(saved.pgcn).wrapping_sub(1))
                .map(|(i, _)| Object::Title(i))
                .ok_or("The playing disc's saved resume title is missing from the project.")?;
            nav.resume = Some((title, usize::from(saved.cell), saved.sprm));
        }
        let listing = nav.listing()?;
        Ok((nav, listing))
    }
    pub fn start(
        mut project: QuarkProject,
        key: &str,
        draft: &str,
    ) -> Result<(Self, Listing), String> {
        let (mut current, mut slot) = (Object::First, Slot::Entry);
        let mut found = key == "firstPlay";
        if found {
            project.settings.first_play_script = draft.into();
        }
        for (idx, m) in project.menus.iter_mut().enumerate() {
            for (s, name, src) in [
                (Slot::Entry, "preScript", &mut m.pre_script),
                (Slot::End, "postScript", &mut m.post_script),
            ] {
                if key == format!("menu:{}:{name}", m.id) {
                    *src = draft.into();
                    current = Object::Menu(idx);
                    slot = s;
                    found = true;
                }
            }
            for (i, b) in m.buttons.iter_mut().enumerate() {
                if key == format!("button:{}:{}", m.id, b.id) {
                    b.command = draft.into();
                    current = Object::Menu(idx);
                    slot = Slot::Button(u8::try_from(i + 1).map_err(|_| "Invalid button")?);
                    found = true;
                }
            }
        }
        for (idx, t) in project.titles.iter_mut().enumerate() {
            for (s, name, src) in [
                (Slot::Entry, "preScript", &mut t.pre_script),
                (Slot::End, "postScript", &mut t.post_script),
            ] {
                if key == format!("title:{}:{name}", t.id) {
                    *src = draft.into();
                    current = Object::Title(idx);
                    slot = s;
                    found = true;
                }
            }
        }
        if !found {
            return Err("Script is no longer in this project".into());
        }
        let mut nav = Self {
            project,
            current,
            slot,
            cell: 1,
            vts: 0,
            layouts: BTreeMap::new(),
            resume: None,
        };
        nav.vts = nav.object_vts(current);
        let listing = nav.listing()?;
        Ok((nav, listing))
    }
    pub fn context_key(&self) -> String {
        match self.current {
            Object::First => "firstPlay".into(),
            Object::Title(i) => format!("title:{}:preScript", self.project.titles[i].id),
            Object::Menu(i) => format!("menu:{}:preScript", self.project.menus[i].id),
        }
    }
    fn object_vts(&self, obj: Object) -> u8 {
        match obj {
            Object::First => 0,
            Object::Title(i) => self.project.titles[i].vts,
            Object::Menu(i) => {
                let m = &self.project.menus[i];
                if m.domain.eq_ignore_ascii_case("vmgm") {
                    0
                } else {
                    m.vts
                }
            }
        }
    }
    fn layout(&mut self) -> Result<&Layout, String> {
        if let std::collections::btree_map::Entry::Vacant(v) = self.layouts.entry(self.current) {
            let mut l = Layout {
                sequential: true,
                ..Layout::default()
            };
            match self.current {
                Object::First => {}
                Object::Menu(i) => {
                    let m = &self.project.menus[i];
                    let domain = if m.domain.eq_ignore_ascii_case("vmgm") {
                        VmDomain::Vmgm
                    } else {
                        VmDomain::Vtsm
                    };
                    let (layout, primary) = menu_navigation(m, domain)?;
                    if let Some(nav) = layout {
                        l.cells.clone_from(&nav.cell_start_gops);
                        l.read_cell_commands(&nav);
                        for &c in &nav.pgc.program_map {
                            l.programs.push(
                                *l.cells
                                    .get(usize::from(c).wrapping_sub(1))
                                    .ok_or("Menu program references a missing cell")?,
                            );
                        }
                        (l.next, l.previous, l.up) = (
                            nav.pgc.next_pgc_nr,
                            nav.pgc.prev_pgc_nr,
                            nav.pgc.goup_pgc_nr,
                        );
                        // Still menus can emit several NAV packs after the last GOP
                        // in a cell. Their GOP count already equals the next cell's start.
                        let timed = nav.timing.len() == nav.highlights.len();
                        for (index, h) in nav.highlights.into_iter().enumerate() {
                            if h.hli.gi.hli_ss != 0 && !h.hli.button_group(0).is_empty() {
                                let cell = if timed {
                                    usize::from(nav.timing[index].cell)
                                } else {
                                    l.cells.partition_point(|&g| g <= h.gop)
                                };
                                l.banks.entry(cell).or_insert(h.hli);
                            }
                        }
                    } else if !m.video_path.is_empty()
                        || !m.background_image_path.is_empty()
                        || !m.overlay_image_path.is_empty()
                        || primary.is_some()
                    {
                        l.cells.push(0);
                        l.programs.push(0);
                    }
                    if l.banks.is_empty()
                        && let Some(h) = primary
                    {
                        l.banks.insert(1, h);
                    }
                }
                Object::Title(i) => {
                    let t = &self.project.titles[i];
                    l.chapters = t.chapters.iter().map(|c| c.gop_index).collect();
                    if l.chapters.is_empty() {
                        l.chapters.push(0);
                    }
                    let layout = if t.navigation_path.is_empty() {
                        None
                    } else {
                        let bytes = std::fs::read(&t.navigation_path)
                            .map_err(|e| format!("{}: {e}", t.navigation_path))?;
                        Some(
                            quark_ifo::pgc_layout::PgcLayout::parse(&bytes)
                                .map_err(|e| e.to_string())?,
                        )
                    };
                    let result = quark_ifo::title_navigation(&l.chapters, layout.as_ref())
                        .map_err(|e| e.to_string())?;
                    l.cells = result.cell_gops;
                    l.programs = result.program_gops;
                    l.chapters = result.chapters;
                    if let Some(nav) = layout {
                        (l.next, l.previous, l.up) = (
                            nav.pgc.next_pgc_nr,
                            nav.pgc.prev_pgc_nr,
                            nav.pgc.goup_pgc_nr,
                        );
                        l.read_cell_commands(&nav);
                    }
                }
            }
            v.insert(l);
        }
        Ok(&self.layouts[&self.current])
    }
    fn listing(&mut self) -> Result<Listing, String> {
        let slot = self.slot;
        if let Slot::Cell(n, word) = slot {
            let (id, name, domain) = match self.current {
                Object::Title(i) => {
                    let t = &self.project.titles[i];
                    (&t.id, &t.name, "vtst")
                }
                Object::Menu(i) => {
                    let m = &self.project.menus[i];
                    (
                        &m.id,
                        &m.name,
                        if self.object_vts(self.current) == 0 {
                            "vmgm"
                        } else {
                            "vtsm"
                        },
                    )
                }
                Object::First => return Err("First Play has no cell commands".into()),
            };
            return Ok(Listing {
                key: format!("cell:{domain}:{id}:{n}"),
                label: format!("{name} › Cell command {n}"),
                domain,
                source: format!("dvd_command({:016X});", u64::from_be_bytes(word.0)),
                button: false,
            });
        }
        let suffix = if slot == Slot::End {
            "postScript"
        } else {
            "preScript"
        };
        let phase = if slot == Slot::End { "End" } else { "Entry" };
        match self.current {
            Object::First => Ok(Listing {
                key: "firstPlay".into(),
                label: "First Play".into(),
                source: self.project.settings.first_play_script.clone(),
                domain: "fp",
                button: false,
            }),
            Object::Title(i) => {
                let t = &self.project.titles[i];
                Ok(Listing {
                    key: format!("title:{}:{suffix}", t.id),
                    label: format!("{} › {phase}", t.name),
                    source: if slot == Slot::End {
                        &t.post_script
                    } else {
                        &t.pre_script
                    }
                    .clone(),
                    domain: "vtst",
                    button: false,
                })
            }
            Object::Menu(i) => {
                let domain = if self.object_vts(self.current) == 0 {
                    "vmgm"
                } else {
                    "vtsm"
                };
                if let Slot::Button(n) = slot {
                    let cell = self.cell;
                    let word = self
                        .layout()?
                        .banks
                        .get(&cell)
                        .and_then(|h| h.button_group(0).get(usize::from(n) - 1))
                        .map(|b| b.command);
                    let m = &self.project.menus[i];
                    let authored = m.buttons.get(usize::from(n) - 1);
                    if let Some(b) = authored
                        && (word.is_none()
                            || mapped_commands(&b.command, domain, true)
                                .map_err(|e| e.to_string())?
                                .first()
                                .map(|p| p.1)
                                == word)
                    {
                        return Ok(Listing {
                            key: format!("button:{}:{}", m.id, b.id),
                            label: format!("{} › Button {n} · {}", m.name, b.label),
                            source: b.command.clone(),
                            domain,
                            button: true,
                        });
                    }
                    let VmCommand(bytes) = word.ok_or("Button is missing from this cell")?;
                    let hex = u64::from_be_bytes(bytes);
                    return Ok(Listing {
                        key: format!("bank:{}:{cell}:{n}", m.id),
                        label: format!("{} › Cell {cell} › Button {n}", m.name),
                        source: format!("dvd_command({hex:016X});"),
                        domain,
                        button: true,
                    });
                }
                let m = &self.project.menus[i];
                Ok(Listing {
                    key: format!("menu:{}:{suffix}", m.id),
                    label: format!("{} › {phase}", m.name),
                    source: if slot == Slot::End {
                        &m.post_script
                    } else {
                        &m.pre_script
                    }
                    .clone(),
                    domain,
                    button: false,
                })
            }
        }
    }
    fn enter(&mut self, obj: Object, regs: &mut Registers) -> Result<Landing, String> {
        self.current = obj;
        self.slot = Slot::Entry;
        self.cell = 1;
        let vts = self.object_vts(obj);
        if vts != 0 || obj == Object::First {
            self.vts = vts;
        }
        self.seed_address(regs);
        Ok(Landing::Script(self.listing()?))
    }
    pub fn seed_address(&self, regs: &mut Registers) {
        let vts = self.object_vts(self.current);
        match self.current {
            Object::First => {}
            Object::Menu(i) => {
                regs.sprm[6] = self.project.menus[..=i]
                    .iter()
                    .filter(|m| {
                        m.domain.eq_ignore_ascii_case(&self.project.menus[i].domain)
                            && (vts == 0 || m.vts == vts)
                    })
                    .count() as u16;
            }
            Object::Title(i) => {
                let local = self.project.titles[..=i]
                    .iter()
                    .filter(|t| t.vts == vts)
                    .count() as u16;
                regs.sprm[4] = (i + 1) as u16;
                regs.sprm[5] = local;
                regs.sprm[6] = local;
                regs.sprm[7] = 1;
            }
        }
    }
    fn menu(&self, vts: u8, n: u16, entry: bool) -> Result<Object, String> {
        let mut menus = self
            .project
            .menus
            .iter()
            .enumerate()
            .filter(|(i, _)| self.object_vts(Object::Menu(*i)) == vts);
        let item = if entry {
            menus.find(|(_, m)| u16::from(m.menu_id) == n)
        } else {
            menus.nth(usize::from(n).wrapping_sub(1))
        };
        item.map(|(i, _)| Object::Menu(i)).ok_or_else(|| {
            format!(
                "Missing menu {} {n} in VTS {vts}",
                if entry { "entry" } else { "PGC" }
            )
        })
    }
    fn local_title(&self, n: u16) -> Result<Object, String> {
        self.project
            .titles
            .iter()
            .enumerate()
            .filter(|(_, t)| t.vts == self.vts)
            .nth(usize::from(n).wrapping_sub(1))
            .map(|(i, _)| Object::Title(i))
            .ok_or_else(|| format!("Missing title {n} in VTS {}", self.vts))
    }
    fn pgc(&self, n: u16) -> Result<Object, String> {
        match self.current {
            Object::Menu(_) => self.menu(self.object_vts(self.current), n, false),
            Object::Title(_) => self.local_title(n),
            Object::First => Err("First Play has no local PGC table".into()),
        }
    }
    pub fn finish(&mut self, regs: &mut Registers) -> Result<Landing, String> {
        if matches!(self.slot, Slot::Cell(..)) {
            return self.next_cell(regs);
        }
        if self.current == Object::First {
            return Ok(Landing::Stop("End of First Play".into()));
        }
        if self.slot == Slot::End {
            let n = self.layout()?.next;
            return if n == 0 {
                Ok(Landing::Stop("End of program chain".into()))
            } else {
                self.enter(self.pgc(n)?, regs)
            };
        }
        if self.layout()?.cells.is_empty() {
            self.slot = Slot::End;
            return Ok(Landing::Script(self.listing()?));
        }
        self.media(regs)
    }
    fn media(&mut self, regs: &mut Registers) -> Result<Landing, String> {
        let cell = self.cell;
        let layout = self.layout()?;
        let gop = *layout
            .cells
            .get(cell.wrapping_sub(1))
            .ok_or_else(|| format!("Invalid destination cell {cell}"))?;
        let program = layout.programs.partition_point(|&g| g <= gop);
        match self.current {
            Object::Title(i) => Ok(Landing::Media(format!(
                "Playing {} · title {} · chapter {} · program {program} · cell {cell}",
                self.project.titles[i].name,
                i + 1,
                regs.sprm[7]
            ))),
            Object::Menu(i) => {
                let active = cell;
                let Some(h) = self.layouts[&self.current].banks.get(&cell) else {
                    return Ok(Landing::Media(format!(
                        "Playing {} · program {program} · cell {cell}",
                        self.project.menus[i].name
                    )));
                };
                self.cell = active;
                let count = h.button_group(0).len() as u8;
                let forced = h.gi.forced_selected_btn;
                if forced > 0 && forced <= count {
                    regs.sprm[8] = u16::from(forced) << 10;
                } else if regs.sprm[8] >> 10 == 0 || regs.sprm[8] >> 10 > u16::from(count) {
                    regs.sprm[8] = 1 << 10;
                }
                Ok(Landing::Menu(
                    format!(
                        "{} · program {program} · cell {active} · waiting for a button",
                        self.project.menus[i].name
                    ),
                    (1..=count).collect(),
                ))
            }
            Object::First => Err("First Play has no media".into()),
        }
    }
    pub fn finish_cell(&mut self, regs: &mut Registers) -> Result<Landing, String> {
        let cell = self.cell;
        let l = self.layout()?;
        if !l.sequential {
            return Err("This PGC uses angle or non-sequential playback".into());
        }
        if let Some(&(n, word)) = l.commands.get(&cell) {
            self.slot = Slot::Cell(
                n,
                word.ok_or_else(|| format!("Cell {cell} references missing cell command {n}"))?,
            );
            return Ok(Landing::Script(self.listing()?));
        }
        self.next_cell(regs)
    }
    fn next_cell(&mut self, r: &mut Registers) -> Result<Landing, String> {
        if self.cell >= self.layout()?.cells.len() {
            self.slot = Slot::End;
            return Ok(Landing::Script(self.listing()?));
        }
        self.cell += 1;
        if matches!(self.current, Object::Title(_)) {
            let cell = self.cell;
            let l = self.layout()?;
            let g = l.cells[cell - 1];
            if let Some(i) = l.chapters.iter().rposition(|&c| c <= g) {
                r.sprm[7] = (i + 1) as u16;
            }
        }
        self.media(r)
    }
    pub fn activate(&mut self, n: u8, regs: &mut Registers) -> Result<Landing, String> {
        self.slot = Slot::Button(n);
        regs.sprm[8] = u16::from(n) << 10;
        Ok(Landing::Script(self.listing()?))
    }
    pub fn transfer(
        &mut self,
        flow: InstructionFlow,
        r: &mut Registers,
    ) -> Result<Landing, String> {
        match flow {
            InstructionFlow::Jump(op) => {
                use JumpCallOp as J;
                match op {
                    J::CallSsFp { rsm_cell }
                    | J::CallSsVmgmMenu { rsm_cell, .. }
                    | J::CallSsVmgmPgc { rsm_cell, .. }
                    | J::CallSsVtsmMenu { rsm_cell, .. } => {
                        self.resume = Some((
                            self.current,
                            if rsm_cell == 0 {
                                self.cell
                            } else {
                                usize::from(rsm_cell)
                            },
                            r.sprm[4..9].try_into().unwrap(),
                        ));
                    }
                    _ => {}
                }
                let obj = match op {
                    J::Exit => return Ok(Landing::Stop("Playback stopped (Exit)".into())),
                    J::JumpSsFp | J::CallSsFp { .. } => Object::First,
                    J::JumpSsVmgmPgc(n) | J::CallSsVmgmPgc { pgcn: n, .. } => {
                        self.menu(0, n, false)?
                    }
                    J::JumpSsVmgmMenu(n) | J::CallSsVmgmMenu { menu_id: n, .. } => {
                        self.menu(0, n.into(), true)?
                    }
                    J::JumpSsVtsm { vts, ttn, menu_id } => {
                        r.sprm[5] = ttn.into();
                        self.menu(vts, menu_id.into(), true)?
                    }
                    J::CallSsVtsmMenu { menu_id, .. } => {
                        self.menu(self.vts, menu_id.into(), true)?
                    }
                    J::JumpTt(n) => {
                        let idx = usize::from(n).wrapping_sub(1);
                        self.project
                            .titles
                            .get(idx)
                            .ok_or_else(|| format!("Missing global title {n}"))?;
                        Object::Title(idx)
                    }
                    J::JumpVtsTt(n) => self.local_title(n.into())?,
                    J::JumpVtsPtt { ttn, pttn } => {
                        let title = self.local_title(ttn.into())?;
                        let dest = self.enter(title, r)?;
                        self.seek_chapter(pttn, r)?;
                        return Ok(dest);
                    }
                };
                self.enter(obj, r)
            }
            InstructionFlow::Link(link) => {
                use LinkSubOp as S;
                match link {
                    LinkOp::Pgcn(n) => return self.enter(self.pgc(n)?, r),
                    LinkOp::Cn { cn, .. } => self.cell = usize::from(cn),
                    LinkOp::Pgn { pgn, .. } => self.seek_program(usize::from(pgn))?,
                    LinkOp::Pttn { pttn, .. } => self.seek_chapter(pttn, r)?,
                    LinkOp::Sub { op, .. } => match op {
                        S::LinkTopPgc => return self.enter(self.current, r),
                        S::LinkNextPgc | S::LinkPrevPgc | S::LinkGoUpPgc => {
                            let l = self.layout()?;
                            let n = match op {
                                S::LinkNextPgc => l.next,
                                S::LinkPrevPgc => l.previous,
                                _ => l.up,
                            };
                            return self.enter(self.pgc(n)?, r);
                        }
                        S::LinkTailPgc => {
                            self.slot = Slot::End;
                            return Ok(Landing::Script(self.listing()?));
                        }
                        S::LinkTopCell => {}
                        S::LinkNextCell => self.cell += 1,
                        S::LinkPrevCell => self.cell = self.cell.saturating_sub(1),
                        S::LinkTopPg | S::LinkNextPg | S::LinkPrevPg => {
                            let cell = self.cell;
                            let l = self.layout()?;
                            let gop = l
                                .cells
                                .get(cell.wrapping_sub(1))
                                .ok_or("Missing current cell")?;
                            let p = l.programs.partition_point(|g| g <= gop);
                            self.seek_program(match op {
                                S::LinkNextPg => p + 1,
                                S::LinkPrevPg => p.saturating_sub(1),
                                _ => p,
                            })?;
                        }
                        S::Rsm => {
                            let (obj, c, regs) = self
                                .resume
                                .ok_or("No saved title resume point in this run")?;
                            self.current = obj;
                            self.vts = self.object_vts(obj);
                            self.cell = c;
                            r.sprm[4..9].copy_from_slice(&regs);
                            return self.media(r);
                        }
                        S::Nop => return Err("Unexpected no-op transfer".into()),
                    },
                }
                if matches!(self.current, Object::Title(_)) && !matches!(link, LinkOp::Pttn { .. })
                {
                    let cell = self.cell;
                    let l = self.layout()?;
                    if let Some(g) = l.cells.get(cell.wrapping_sub(1))
                        && let Some(i) = l.chapters.iter().rposition(|c| c <= g)
                    {
                        r.sprm[7] = (i + 1) as u16;
                    }
                }
                self.media(r)
            }
            _ => Err("Instruction did not transfer".into()),
        }
    }
    fn seek_program(&mut self, p: usize) -> Result<(), String> {
        let l = self.layout()?;
        let g = l
            .programs
            .get(p.wrapping_sub(1))
            .ok_or_else(|| format!("Missing program {p}"))?;
        self.cell = l
            .cells
            .binary_search(g)
            .map_err(|_| "Program has no entry cell")?
            + 1;
        Ok(())
    }
    fn seek_chapter(&mut self, n: u16, r: &mut Registers) -> Result<(), String> {
        if !matches!(self.current, Object::Title(_)) {
            return Err("Chapter link outside a title".into());
        }
        let l = self.layout()?;
        let g = l
            .chapters
            .get(usize::from(n).wrapping_sub(1))
            .ok_or_else(|| format!("Missing chapter {n}"))?;
        self.cell = l
            .cells
            .binary_search(g)
            .map_err(|_| "Chapter has no entry cell")?
            + 1;
        r.sprm[7] = n;
        Ok(())
    }
}
