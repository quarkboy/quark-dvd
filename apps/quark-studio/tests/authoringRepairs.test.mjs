import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";

const vite = await createServer({
  configFile: false,
  optimizeDeps: { noDiscovery: true, include: [] },
  server: { middlewareMode: true, hmr: false },
});
after(() => vite.close());
const { DEFAULT_PROJECT, makeDefaultMenu, makeDefaultTitle } =
  await vite.ssrLoadModule("/src/domain/project.ts");
const { reviewRemoval } = await vite.ssrLoadModule(
  "/src/domain/objectRemoval.ts",
);
const { freeButtonPosition } = await vite.ssrLoadModule(
  "/src/domain/stillMenu.ts",
);

test("deleting an episode reviews removed links and preserves global and local destinations", () => {
  const p = structuredClone(DEFAULT_PROJECT);
  p.titles = ["one", "two", "three", "other"].map((id, i) =>
    makeDefaultTitle({
      id,
      name: id,
      vts: i === 3 ? 2 : 1,
      postScript: "exit;",
    }),
  );
  p.titles[0].postScript = "jump_tt(2); // jump_tt(3)";
  p.titles[3].preScript = "jump_vts_tt(1);";
  p.settings.firstPlayScript = "jump_tt(3);";
  const m = makeDefaultMenu({ id: "main", vts: 1 });
  m.buttons = [
    "jump_vts_ptt(2, 1);",
    "jump_vts_ptt(3, 1);",
    "dvd_command(3002000000030000);",
  ].map((command, i) => ({ ...m.buttons[0], id: i + 1, command }));
  p.menus = [m];
  const target = { kind: "title", id: "two" };
  const review = reviewRemoval(p, target);
  const manual = review.impacts.filter((i) => !i.after);
  assert.equal(manual.length, 2);
  assert.deepEqual(
    manual[1].options.map((t) => t.id),
    ["one", "three"],
  );
  const { project: after } = reviewRemoval(
    p,
    target,
    new Map(manual.map((i) => [i.key, "one"])),
  );
  assert.equal(after.titles[0].postScript, "jump_tt(1); // jump_tt(3)");
  assert.equal(after.settings.firstPlayScript, "jump_tt(2);");
  assert.equal(after.titles[2].preScript, "jump_vts_tt(1);");
  assert.deepEqual(
    after.menus[0].buttons.map((b) => b.command),
    [
      "jump_vts_ptt(1, 1);",
      "jump_vts_ptt(2, 1);",
      "dvd_command(3002000000020000);",
    ],
  );
  assert.equal(p.titles.length, 4);
});

test("deleting a scene page preserves the surviving page in the same DVD domain", () => {
  const p = structuredClone(DEFAULT_PROJECT);
  p.menus = ["root", "page1", "page2", "foreign"].map((id, i) =>
    makeDefaultMenu({
      id,
      name: id,
      vts: i === 3 ? 2 : 1,
      postScript: "exit;",
    }),
  );
  p.menus[0].buttons[0].command = "link_pgcn(2);";
  p.menus[0].buttons[1].command = "link_pgcn(3);";
  p.menus[3].buttons[0].command = "link_pgcn(2);";
  const target = { kind: "menu", id: "page1" };
  const hit = reviewRemoval(p, target).impacts.find((i) => !i.after);
  assert.deepEqual(
    hit.options.map((m) => m.id),
    ["root", "page2"],
  );
  const result = reviewRemoval(p, target, new Map([[hit.key, "root"]])).project;
  assert.deepEqual(
    result.menus[0].buttons.slice(0, 2).map((b) => b.command),
    ["link_pgcn(1);", "link_pgcn(2);"],
  );
  assert.equal(result.menus[2].buttons[0].command, "link_pgcn(2);");
});

test("new button placement clears existing inclusive rectangles on both DVD rasters", () => {
  for (const height of [480, 576]) {
    const used = [{ x1: 0, x2: 400, y1: 0, y2: height - 1 }];
    const next = freeButtonPosition(used, height);
    assert.ok(next.x1 > 400 && next.x2 < 720 && next.y2 < height);
    assert.equal(next.y1 % 2, 0);
    const narrow = [
      {x1: 0, x2: 200, y1: 0, y2: height - 1},
      {x1: 442, x2: 719, y1: 0, y2: height - 1}
    ];
    assert.equal(freeButtonPosition(narrow, height).x1, 201);
  }
});
