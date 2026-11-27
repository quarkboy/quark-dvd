import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";

const vite = await createServer({configFile:false, optimizeDeps:{noDiscovery:true,include:[]},server:{middlewareMode:true,hmr:false}});
after(() => vite.close());
const {DEFAULT_PROJECT,makeDefaultTitle} = await vite.ssrLoadModule("/src/domain/project.ts");
const {resolveDestination,replaceScript,scriptInfo} = await vite.ssrLoadModule("/src/domain/qvm.ts");

test("compiled references use global title order, VTS-local numbers and physical program starts", async () => {
  const p = structuredClone(DEFAULT_PROJECT);
  const imported = makeDefaultTitle({id:"local",name:"Episodes",vts:2,navigationPath:"layout",
    chapters:[{name:"Opening",gopIndex:12},{name:"Repeat",gopIndex:12},{name:"Credits",gopIndex:20}]});
  p.titles = [makeDefaultTitle(),imported];
  const owner = {kind:"title",id:"local",slot:"preScript"};
  const dest = (kind,number,part=1) => resolveDestination(p,owner,{kind,number,part,vts:0},
    async path => {assert.equal(path,"layout");return {programs:[0,7,12],cells:[0,3,7,12]};});
  assert.match((await dest("title",1)).label,/Main Feature/);
  assert.equal((await dest("vtsTitle",1,2)).gop,12);
  assert.equal((await dest("chapter",2)).gop,12);
  assert.equal((await dest("program",2)).gop,7);
  assert.equal((await dest("program",4)).gop,20);
  assert.equal((await dest("cell",2)).gop,3);
  assert.equal((await dest("program",5)).gop,undefined);
});

test("editing one overlapping button preserves the neighboring command and original document", () => {
  const p=structuredClone(DEFAULT_PROJECT), menu=p.menus[0];
  const raw="dvd_command(560400000C000007);";
  menu.buttons=[5,6].map(id=>({...menu.buttons[0],id,command:raw}));
  const owner={kind:"button",id:menu.id,button:5};
  const next=replaceScript(p,owner,"jump_vts_tt(1);");
  assert.equal(scriptInfo(p,owner).source,raw);
  assert.equal(scriptInfo(next,owner).source,"jump_vts_tt(1);");
  assert.equal(scriptInfo(next,{...owner,button:6}).source,raw);
});
