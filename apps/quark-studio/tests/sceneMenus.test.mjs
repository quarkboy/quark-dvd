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
