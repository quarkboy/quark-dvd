import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";

const vite = await createServer({ configFile: false, optimizeDeps: { noDiscovery: true, include: [] }, server: { middlewareMode: true, hmr: false } });
after(() => vite.close());
const { scenePages, discChapters, menuJump, chapterJump, authoredFocus } = await vite.ssrLoadModule("/src/domain/sceneMenus.ts");
const { DEFAULT_PROJECT, makeDefaultMenu, makeDefaultTitle } = await vite.ssrLoadModule("/src/domain/project.ts");

test("scene buttons address the selected title and menu within their VTS", () => {
  const project = structuredClone(DEFAULT_PROJECT);
  const parent = makeDefaultMenu({ id: "parent", vts: 2, languageUnit: 0x656e });
  project.menus = [makeDefaultMenu({ domain: "VMGM" }), makeDefaultMenu({ vts: 1 }), parent, makeDefaultMenu({ id: "other", vts: 2 })];
  const chapters = Array.from({length: 7}, (_, i) => ({ name: "Scene " + (i + 1), gopIndex: i * 3 }));
  const title = makeDefaultTitle({ id: "feature", vts: 2, chapters });
  project.titles.push(makeDefaultTitle({ id: "bonus", vts: 2 }), title);
  for (const standard of ["PAL", "NTSC"]) for (const perPage of [4, 6]) {
    project.settings.standard = standard;
    const pages = scenePages(project, title, parent, perPage);
    assert.equal(new Set(pages.map(p => p.id)).size, 2);
    assert.deepEqual(pages.map(p => menuJump(p.postScript)), [3,4]);
    for (const [i, page] of pages.entries()) {
      assert.equal(page.languageUnit, parent.languageUnit);
      const { buttons } = page;
      assert.equal(menuJump(buttons.find(b => b.label === "Back").command), 1);
      assert.equal(menuJump(buttons.find(b => b.label === (i ? "Previous" : "Next")).command), i ? 3 : 4);
      const targets = buttons.filter(b => chapterJump(b.command));
      for (const [j, b] of targets.entries()) {
        assert.deepEqual(chapterJump(b.command), {title: 2, part: i * perPage + j + 1});
        assert.equal(b.label, chapters[i * perPage + j].name);
      }
      const seen = new Set();
      let b = buttons[0];
      while (!seen.has(b.id)) { seen.add(b.id); b = buttons[b.right - 1]; }
      assert.equal(seen.size, buttons.length);
      for (const b of buttons) {
        assert.ok(b.x1 < b.x2 && b.x2 < 720 && b.y1 < b.y2 && b.y2 < (standard === "PAL" ? 576 : 480));
        for (const dir of ["up", "down", "left", "right"]) assert.ok(buttons.some(dest => dest.id === b[dir]));
      }
    }
  }
  assert.throws(() => scenePages(project, title, project.menus[0], 4), /same title set/);
});

test("authored GOPs and imported PTT numbers use their respective on-disc ordering", () => {
  const title = makeDefaultTitle({chapters: [{name:"Last",gopIndex:9},{name:"Middle",gopIndex:4},{name:"Alternate",gopIndex:4}]});
  assert.deepEqual(discChapters(title).map(c => c.gopIndex), [0,4,9]);
  assert.deepEqual(discChapters({...title,navigationPath:"layout.bin"}), title.chapters);
});

test("remote preview follows only whole commands and preserves authored focus", () => {
  assert.deepEqual(chapterJump("JumpVTS_PTT tt=2, ptt=4"), {title:2, part:4});
  assert.equal(menuJump("LinkPGCN 3"), 3);
  assert.equal(menuJump("dvd_command(0); // link_pgcn(3)"), null);
  assert.equal(chapterJump("if (g0) jump_vts_ptt(1,2);"), null);
  const parent = makeDefaultMenu({ preScript: "set_hl_btn(2);" });
  assert.equal(authoredFocus(parent), 2);
  assert.equal(authoredFocus({...parent, navigationPath:"layout.bin"}), null);
  assert.equal(authoredFocus({...parent, preScript:"g0 = 2; set_hl_btn(1);"}), null);
});

test("built-disc comparisons distinguish identical local addresses in different title sets", async () => {
  const {actualDestination, expectedDestination, sameDestination, buttonAddress, analysisPath} = await vite.ssrLoadModule("/src/domain/buildTest.ts");
  const project = structuredClone(DEFAULT_PROJECT);
  project.titles.push(makeDefaultTitle({id:"t2", vts:2}));
  const menu = makeDefaultMenu({id:"m2", vts:2});
  project.menus.push(menu);
  const btn = menu.buttons[0];
  btn.command = "jump_vts_ptt(1, 3);";
  assert.deepEqual(buttonAddress(project, menu, btn), {vts:2, pgcn:1, button:1});
  const expected = expectedDestination(project, menu, btn);
  const snap = {status:{ kind:"title", vts:2, title:1 },sprm:[0,0,0,0,2,1,1,3]};
  assert.ok(sameDestination(expected, actualDestination(snap)));
  assert.ok(!sameDestination(expected, actualDestination({...snap,status:{...snap.status,vts:1}})));
  const built = {report:{isoPath:"rebuilt.iso",videoTsDir:"out/VIDEO_TS"}};
  assert.equal(analysisPath("reference","source.iso",built),"source.iso");
  assert.equal(analysisPath("iso","source.iso",built),"rebuilt.iso");
  assert.equal(analysisPath("folder","source.iso",built),"out/VIDEO_TS");
});

test("relinking preserves assignments and leaves ambiguous filenames for the author", async () => {
  const { suggestedRelinks, relinkProjectMedia } = await vite.ssrLoadModule("/src/domain/relinkMedia.ts");
  const old = "Z:\\media\\feature.m2v";
  const replacement = "/restored/feature.m2v";
  const found = [{path: old, candidates: [replacement]}, {path: "/a/clip.mp2", candidates:["/x/clip.mp2"]},
    {path: "/b/CLIP.mp2", candidates:["/x/clip.mp2"]}, {path: "/scene.m2v", candidates:["/a/scene.m2v","/b/scene.m2v"]}];
  assert.deepEqual([...suggestedRelinks(found)], [[old,replacement]]);
  const p = structuredClone(DEFAULT_PROJECT);
  p.meta.sourceDiscPath = old;
  p.assets = [{id:"a",name:"Feature",path:old,size:123,probe:{codec:"mpeg2"},category:"video"}];
  const t = makeDefaultTitle({videoPath:old,subtitleTracks:[{path:old,label:"Commentary",language:"fr",physicalIndex:7}]});
  p.titles = [t];
  const m = makeDefaultMenu({navigationPath: old, alternateOverlays:[{index:2,path:old}]});
  m.buttons[0].imagePath = old;
  p.menus = [m];
  const repaired = relinkProjectMedia(p,suggestedRelinks(found));
  assert.equal(repaired.meta.sourceDiscPath,old);
  assert.equal(repaired.assets[0].probe,undefined);
  assert.deepEqual(repaired.titles[0].subtitleTracks,[{path:replacement,label:"Commentary",language:"fr",physicalIndex:7}]);
  assert.equal(repaired.menus[0].buttons[0].imagePath,replacement);
  assert.equal(repaired.menus[0].alternateOverlays[0].index,2);
  assert.equal(repaired.menus[0].alternateOverlays[0].path,replacement);
  assert.equal(t.videoPath,old);
});

test("authored and imported chapter merges preserve labels and physical playback order", async () => {
  const {applyChapterMarks} = await vite.ssrLoadModule("/src/domain/chapterMarks.ts");
  const chapters=[{name:"Opening",gopIndex:0},{name:"Finale",gopIndex:50}];
  const preview = {chapters:[{gopIndex:25,snappedTc:"00:00:12:00"},{gopIndex:50,snappedTc:"00:00:24:00"}]};
  const t=makeDefaultTitle({chapters});
  assert.deepEqual(applyChapterMarks(t,preview,true).map(c=>c.gopIndex),[0,25,50]);
  assert.equal(applyChapterMarks(t,preview,true)[2].name,"Finale");
  assert.deepEqual(applyChapterMarks({...t,navigationPath:"imported.nav"},preview,true).map(c=>c.gopIndex),[0,50,25]);
  assert.deepEqual(t.chapters,chapters);
});

test("track creation respects physical stream identities and unspecified language", async () => {
  const {newTrack,trackLanguage} = await vite.ssrLoadModule("/src/domain/titleTracks.ts");
  const title=makeDefaultTitle({audioTracks:[{label:"Main",path:"m.ac3",language:"ja",physicalIndex:1}]});
  assert.deepEqual(newTrack(title,"audio","c.ac3","Commentary"), {label:"Commentary",language:"",path:"c.ac3",physicalIndex:0});
  assert.equal(trackLanguage(""),"Unspecified");
  assert.equal(trackLanguage("ja"),"Japanese");
  title.audioTracks=Array.from({length:8},(_,i)=>({label:"",path:"",language:"",physicalIndex:i}));
  assert.equal(newTrack(title,"audio"),null);
  title.subtitleTracks=Array.from({length:32},()=>({label:"",path:"",language:""}));
  assert.equal(newTrack(title,"subtitle"),null);
});

const {reviewChapterEdit,withBankJumps,commitChapterEdit,impactKey} = await vite.ssrLoadModule("/src/domain/chapterEdit.ts");
const {openDocument,projectReducer} = await vite.ssrLoadModule("/src/domain/projectHistory.ts");

function chapterProject() {
  const project = structuredClone(DEFAULT_PROJECT);
  const chapters = [0,7,15,22].map((gopIndex,i) => ({name:`Scene ${i+1}`,gopIndex}));
  const title=makeDefaultTitle({id:"film",vts:2,chapters});
  project.titles=[makeDefaultTitle({id:"first-set",vts:1}),makeDefaultTitle({id:"extra",vts:2}),title];
  const scene=makeDefaultMenu({id:"scene",name:"Scene selection",vts:2});
  const direct={...scene.buttons[0],id:1,label:"Sunset",command:"jump_vts_ptt(2, 3);"};
  scene.buttons=[direct,{...direct,id:2,label:"Sunset again",command:"dvd_command(3005000300020000); // GOP 15"},
    {...direct,id:3,label:"Bonus",command:"jump_vts_ptt(1, 3);"},
    {...direct,id:4,label:"Conditional",command:"if (g0 == 1) jump_vts_ptt(2, 3);"}];
  project.menus=[scene,{...scene,id:"other",vts:1},{...scene,id:"vmg",domain:"VMGM"}];
  return {project,title,scene,chapters};
}

test("chapter insertion updates direct links only in the target title set", () => {
  const {project,title,chapters,scene}=chapterProject();
  const next=[...chapters,{name:"Intro",gopIndex:4}];
  const review=reviewChapterEdit(project,title,next);
  assert.deepEqual(review.impacts.map(r=>[r.buttonId,r.oldPart,r.newPart]),[[1,3,4],[2,3,4]]);
  assert.ok(review.inspect.includes("Scene selection → Conditional"));
  const result=commitChapterEdit(review,new Map());
  assert.deepEqual(result.menus[0].buttons.map(b=>b.command),["jump_vts_ptt(2, 4);","jump_vts_ptt(2, 4);",scene.buttons[2].command,scene.buttons[3].command]);
  assert.equal(result.menus[1],project.menus[1]);
  assert.equal(result.menus[2],project.menus[2]);
  assert.equal(project.menus[0].buttons[0].command,"jump_vts_ptt(2, 3);");
  assert.deepEqual(chapterJump("jump_vts_ptt(0x02, 0x03); # Scene"),{title:2,part:3});
});

test("deleting a targeted chapter requires a replacement for each button", () => {
  const {project,title,chapters}=chapterProject();
  const review=reviewChapterEdit(project,title,chapters.filter(c=>c!==chapters[2]));
  assert.deepEqual(review.impacts.map(r=>r.newPart),[null,null]);
  const choices=new Map([[impactKey(review.impacts[0]),1]]);
  assert.throws(()=>commitChapterEdit(review,choices),/Choose a destination/);
  choices.set(impactKey(review.impacts[1]),3);
  const result=commitChapterEdit(review,choices);
  assert.deepEqual(result.menus[0].buttons.slice(0,2).map(b=>chapterJump(b.command).part),[1,3]);
});

test("moving a marker follows the edited scene, including repeated imported chapter stops", () => {
  const {project,title,chapters}=chapterProject();
  const moved={...chapters[2],gopIndex:3};
  const next=chapters.map(c=>c===chapters[2]?moved:c);
  const edit=reviewChapterEdit(project,title,next,{from:chapters[2],to:moved});
  assert.deepEqual(edit.impacts.map(r=>r.newPart),[2,2]);
  title.navigationPath="title.qmn";
  const repeat={name:"Reprise",gopIndex:7};
  title.chapters=[chapters[0],chapters[1],repeat,chapters[2]];
  const deleted=reviewChapterEdit(project,title,[chapters[0],chapters[1],chapters[2]]);
  assert.deepEqual(deleted.impacts.map(r=>r.newPart),[null,null]);
});

test("independent imported button banks retain their original address across successive edits", () => {
  const {project,title,scene,chapters}=chapterProject();
  scene.navigationPath="menu.qmn";
  const source={group:2,button:1,title:2,part:3};
  const banks=new Map([["menu.qmn",[source]]]);
  const review=withBankJumps(reviewChapterEdit(project,title,[...chapters,{name:"A",gopIndex:4}]),banks);
  let result=commitChapterEdit(review,new Map());
  assert.deepEqual(result.menus[0].bankChapterEdits,[{...source,target:4}]);
  const t=result.titles[2];
  const second=withBankJumps(reviewChapterEdit(result,t,chapters),banks);
  const hidden=second.impacts.find(row=>row.bank);
  assert.deepEqual([hidden.oldPart,hidden.newPart],[4,3]);
  result=commitChapterEdit(second,new Map());
  assert.deepEqual(result.menus[0].bankChapterEdits,[]);
});

test("undo restores chapters and links as one edit and respects saved document ownership", () => {
  const {project,title,chapters}=chapterProject();
  const edited=commitChapterEdit(reviewChapterEdit(project,title,[...chapters,{gopIndex:4,name:"New"}]),new Map());
  let state=openDocument(project);
  const documentId=state.documentId;
  state=projectReducer(state,{type:"edit",update:()=>edited,label:"chapter edit"});
  assert.equal(state.history.length,1);
  state=projectReducer(state,{type:"undo"});
  assert.equal(state.project,project);
  assert.equal(state.project,state.saved);
  state=projectReducer(state,{type:"saved",snapshot:edited,documentId});
  assert.notEqual(state.project,state.saved);
  state=projectReducer(state,{type:"open",project});
  state=projectReducer(state,{type:"saved",snapshot:edited,documentId});
  assert.equal(state.project,state.saved);
  assert.equal(state.history.length,0);
});

test("title endings name only directly addressable destinations and preserve opaque scripts", async () => {
  const {endActions, readEndAction} = await vite.ssrLoadModule("/src/domain/titleEnd.ts");
  const {buildProjectNavGraph} = await vite.ssrLoadModule("/src/domain/projectNavGraph.ts");
  const p = structuredClone(DEFAULT_PROJECT);
  const a = makeDefaultTitle({id: "a", vts: 2});
  const b = makeDefaultTitle({id: "b", vts: 2, name: "Episode 2"});
  p.titles = [a, makeDefaultTitle({id: "other", vts: 1}), b];
  p.menus = [makeDefaultMenu({vts: 2, menuId: 0}), makeDefaultMenu({vts: 2, menuId: 3, name: "Episodes"}),
    makeDefaultMenu({vts: 2, menuId: 4}), makeDefaultMenu({vts: 2, menuId: 4}), makeDefaultMenu({domain: "VMGM", menuId: 2})];
  const actions = endActions(p, a);
  assert.deepEqual(actions.map(x => x.command), ["jump_vts_tt(1);", "jump_vts_tt(2);", "call_ss_vtsm(3, 1);", "call_ss_vmgm(2, 1);", "exit;"]);
  assert.equal(readEndAction("// (no commands)", actions).kind, "default");
  for (const source of ["if (g1 == 2) jump_vts_tt(2);", "g6 = 999;\ndvd_command(3008000107C00000);", "call_ss_vtsm(3, 3);"]) {
    assert.equal(readEndAction(source, actions).kind, "script");
  }
  for (const [source, to] of [[" jump_vts_tt( 2 ); // next", "VTST:2:2"], ["call_ss_vtsm(3, 1);", "VTSM:2:2"]]) {
    a.postScript = source;
    assert.equal(readEndAction(source, actions).kind, "direct");
    assert.ok(buildProjectNavGraph(p).edges.some(e => e.from === "VTST:2:1" && e.to === to && e.label === "When playback ends"));
  }
});

test("disc map expands each location once and keeps loops, shared branches and cross-set links traceable", async () => {
  const {indexRoutes, routeForest} = await vite.ssrLoadModule("/src/domain/flowRoutes.ts");
  const n = (id, vts, domain) => ({id, label: id, vts, domain});
  const edge = (from, to, label) => ({from, to, label});
  const graph = {nodes: [n("menu", 1, "VTSM"), n("feature", 1, "VTST"), n("first", 0, "FP"),
    n("other", 2, "VTST"), n("isolated", 1, "VTSM")], edges: [
    edge("first", "menu", "Start"), edge("first", "feature", "Skip menu"), edge("menu", "menu", "Repeat"),
    edge("menu", "feature", "Play"), edge("menu", "feature", "Chapter 2"), edge("feature", "menu", "End"),
    edge("menu", "other", "Bonus"), edge("menu", "missing", "Unknown")]};
  const index = indexRoutes(graph);
  const all = routeForest(index, 0);
  assert.deepEqual(all.roots.map(n => n.id), ["first", "isolated"]);
  assert.equal(all.parent.get("feature"), "first");
  assert.equal(all.parent.get("other"), "menu");
  assert.equal(all.parent.size, graph.nodes.length);
  assert.deepEqual(index.incoming.get("menu").map(r => r.from.id), ["first", "menu", "feature"]);
  const play = index.outgoing.get("menu").find(r => r.to.id === "feature");
  assert.deepEqual(play.commands.map(c => c.label), ["Play", "Chapter 2"]);
  assert.equal(index.incoming.get("feature")[1], play);
  assert.ok(!routeForest(index, 1).parent.has("other"));
  assert.ok(index.outgoing.get("menu").some(r => r.to.id === "other"));
});

test("parallel menu buttons retain their names and chapter operands in the route trace", async () => {
  const {buildProjectNavGraph} = await vite.ssrLoadModule("/src/domain/projectNavGraph.ts");
  const {indexRoutes} = await vite.ssrLoadModule("/src/domain/flowRoutes.ts");
  const p = structuredClone(DEFAULT_PROJECT);
  const menu = makeDefaultMenu({domain:"VTSM", vts:1, preScript:"", postScript:"", buttons:[
    {id:1, label:"Play", command:"jump_vts_ptt(1, 1);"},
    {id:2, label:"Again", command:"jump_vts_ptt(1, 1);"},
    {id:3, label:"Finale", command:"JumpVTS_PTT tt=1, ptt=3"}]});
  p.menus = [menu]; p.titles = [makeDefaultTitle({vts:1})];
  const [route] = indexRoutes(buildProjectNavGraph(p)).outgoing.get("VTSM:1:1");
  assert.equal(route.to.id, "VTST:1:1");
  assert.deepEqual(route.commands.map(c => c.trigger), ["Button 1 · Play", "Button 2 · Again", "Button 3 · Finale"]);
  assert.match(route.commands[2].label, /ptt=3/);
});

test("Love Hina's raw return command resolves to its numbered VMGM PGC, independent of comments", async () => {
  const {buildProjectNavGraph} = await vite.ssrLoadModule("/src/domain/projectNavGraph.ts");
  const p = structuredClone(DEFAULT_PROJECT);
  p.menus = [makeDefaultMenu({domain:"VMGM", menuId:0}), makeDefaultMenu({domain:"VMGM", menuId:2})];
  p.titles = [makeDefaultTitle({vts:2, preScript:"", postScript:
    "g6 = 999;\ndvd_command(3008000107C00000); // call_ss_vtsm(3, 1);"
  })];
  const rows = buildProjectNavGraph(p).edges.filter(e => e.from === "VTST:2:1");
  assert.deepEqual(rows.map(e => [e.to, e.trigger]), [["VMGM:1", "When playback ends"]]);
});

test("route replay reports the first mismatch and preserves semantic language checks", async () => {
  const {observe, replayRoute, readPlaybackRoutes} = await vite.ssrLoadModule("/src/domain/playbackRoutes.ts");
  const project = structuredClone(DEFAULT_PROJECT);
  const title = {domain:"VtsTitle", status:{kind:"title",vts:1,title:1}, sprm:[0,0,0,0,0,0,0,1],
    streams:{audioSlot:1,audioLanguage:"ja",subtitleOn:true,subtitleSlot:0,subtitleLanguage:"en"}};
  const facts = observe(project, title);
  assert.equal(facts.audio.label, "Japanese");
  assert.equal(facts.subtitles.label, "English");
  const route = {id:"language",name:"Setup",steps:[{action:"boot",expect:{}},{action:"activate",expect:{audio:facts.audio,subtitles:facts.subtitles}},{action:"finish",expect:{}}]};
  assert.deepEqual(readPlaybackRoutes([route]), [route]);
  let calls = 0;
  const first = await replayRoute(project, route, async () => { calls++; return {...title, streams:{...title.streams,subtitleOn:false}}; });
  assert.equal(first.passed,false); assert.equal(first.step,2); assert.equal(calls,2);
  assert.match(first.message,/English.*Off/);
  assert.equal((await replayRoute(project, route, async () => ({...title,streams:{...title.streams,audioSlot:0}}))).passed,true);
  assert.equal((await replayRoute(project, route, async () => {throw new Error("no menu");})).step,1);
  assert.throws(() => readPlaybackRoutes([{...route,steps:[route.steps[1]]}]), /Invalid playback route/);
});
