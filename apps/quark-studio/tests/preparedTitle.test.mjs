import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";

const vite = await createServer({ configFile: false, optimizeDeps: {noDiscovery: true, include: []}, server: {middlewareMode: true, hmr: false} });
after(() => vite.close());
const { DEFAULT_PROJECT } = await vite.ssrLoadModule("/src/domain/project.ts");
const { createPreparedTitle, candidateKind } = await vite.ssrLoadModule("/src/domain/preparedTitle.ts");
const { assetUsage } = await vite.ssrLoadModule("/src/domain/assetUsage.ts");
const { buildProjectNavGraph } = await vite.ssrLoadModule("/src/domain/projectNavGraph.ts");

test("library usage includes alternate overlays and counts each consuming object once", () => {
  const project = structuredClone(DEFAULT_PROJECT);
  const title = project.titles[0], menu = project.menus[0];
  title.audioTracks = [{path: "shared", language: "en", label: "English"}];
  menu.audioPath = "shared";
  menu.alternateOverlays = [{index: 2, path: "highlight"}];
  menu.buttons[0].imagePath = "highlight";
  const uses = assetUsage(project);
  assert.deepEqual(uses.get("shared"), [title.name + " · VTS 1", menu.name + " · VTS 1"]);
  assert.deepEqual(uses.get("highlight"), [menu.name + " · VTS 1"]);
  assert.equal(uses.has(""), false);
});

test("flow preview and outline address the right authored object across repeated local PGC numbers", () => {
  const project = structuredClone(DEFAULT_PROJECT);
  project.menus.push({...project.menus[0], id: "other-menu", vts: 2});
  project.titles.push({...project.titles[0], id: "other-title", vts: 2});
  const nodes = buildProjectNavGraph(project).nodes;
  assert.equal(nodes.find(n => n.id === "VTSM:2:1").projectId, "other-menu");
  assert.equal(nodes.find(n => n.id === "VTST:2:1").projectId, "other-title");
  assert.equal(nodes.find(n => n.id === "FP").projectId, undefined);
});
function fixture() {
  const project = structuredClone(DEFAULT_PROJECT);
  project.assets = [
    ["v", "video", "feature.m2v"], ["es", "audio", "spanish.ac3"], ["en", "audio", "english.ac3"], ["s", "subp", "captions.sup"],
    ["container", "video", "movie.mkv"], ["graphic", "menu_bg", "menu.jpg"],
  ].map(([id, category, path]) => ({id, category, path, name: id, size: 0, probe: { compliant: true }}));
  const chosen = {video: "v", audio: [{id: "en", language: "EN"}, {id: "es", language: "es"}], subp: [{id: "s", language: ""}]};
  return {project, chosen};
}

test("prepared library selection fills the default menu target and preserves language and track order", async () => {
  const {project, chosen} = fixture();
  const checked = [];
  const next = await createPreparedTitle(project, chosen, "Feature", async (...args) => { checked.push(args); return true; });
  assert.deepEqual(next.project.titles, [next.title]);
  assert.equal(next.title.id, project.titles[0].id);
  assert.equal(next.title.postScript, project.titles[0].postScript);
  assert.deepEqual(next.title.audioTracks.map(t => [t.path, t.language]), [["english.ac3", "en"], ["spanish.ac3", "es"]]);
  assert.equal(next.title.subtitleTracks[0].language, "");
  assert.deepEqual(checked, ["feature.m2v", "english.ac3", "spanish.ac3", "captions.sup"].map(path => [path, "NTSC", true]));
  const second = await createPreparedTitle(next.project, chosen, "Encore", async () => true);
  assert.equal(second.title.vts, 2);
  const same = await createPreparedTitle(next.project, chosen, "Episode Two", async () => true, 1);
  assert.equal(same.title.vts, 1);
  assert.equal(same.project.titles.length, 2);
  assert.deepEqual(second.project.titles[0], next.title);
  assert.equal(project.titles[0].videoPath, "");
});

test("ineligible library roles, external paths and failed live checks cannot create a title", async () => {
  const {project, chosen} = fixture();
  assert.deepEqual(project.assets.filter(candidateKind).map(a => a.id), ["v", "es", "en", "s"]);
  for (const video of ["container", "graphic", "/tmp/external.m2v", "en"]) {
    await assert.rejects(createPreparedTitle(project, {...chosen, video}, "Feature", async () => true), /Asset Library/);
  }
  await assert.rejects(createPreparedTitle(project, chosen, "Feature", async path => path !== "english.ac3"), /en.*Stream check failed/);
  await assert.rejects(createPreparedTitle(project, {...chosen, audio: [...chosen.audio, chosen.audio[0]]}, "Feature", async () => true), /twice/);
  await assert.rejects(createPreparedTitle(project, {...chosen, audio: Array(9).fill(chosen.audio[0])}, "Feature", async () => true), /Too many/);
  assert.equal(project.titles[0].videoPath, "");
});
