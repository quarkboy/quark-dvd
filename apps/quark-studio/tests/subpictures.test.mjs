import assert from "node:assert/strict";
import { after,test } from "node:test";
import { createServer } from "vite";

const vite=await createServer({configFile:false,optimizeDeps:{noDiscovery:true,include:[]},server:{middlewareMode:true,hmr:false}});
after(()=>vite.close());
const {parseSrt,readRecipe}=await vite.ssrLoadModule("/src/domain/subpictureCues.ts");
const {DEFAULT_PGC_CLUT,ycbcrToCssHex,cssHexToYcbcr,getSchemeColorIndex,getSchemeContrast,setSchemeContrast}=await vite.ssrLoadModule("/src/domain/clut.ts");

test("SubRip import preserves multiple lines, milliseconds and editable sources",()=>{
  const cues=parseSrt("\uFEFF1\r\n01:00:00,012 --> 01:00:02,083\r\nOne\r\nTwo\r\n\r\n2\r\n01:00:03,400 --> 01:00:04,050\r\nThree\r\n");
  assert.equal(cues.length,2);assert.equal(cues[0].startTicks,3600012*90);
  assert.equal(cues[0].text,"One\nTwo");assert.equal(cues[1].endTicks,3604050*90);
  assert.deepEqual(readRecipe(JSON.parse(JSON.stringify(cues))),cues);
  assert.throws(()=>parseSrt("bad --> 01:01:00,000\nText"));
  assert.throws(()=>readRecipe([{...cues[0],colors:"?"}]));
});
test("Studio swatches use DVD limited-range Y Cr Cb and each alpha has its own nibble",()=>{
  assert.equal(ycbcrToCssHex(DEFAULT_PGC_CLUT[0]),"#000000");
  assert.equal(ycbcrToCssHex(DEFAULT_PGC_CLUT[1]),"#ffffff");
  assert.equal(cssHexToYcbcr("#ff0000"),0x51f05a);
  assert.equal(ycbcrToCssHex(DEFAULT_PGC_CLUT[4]),"#ff0000");
  const word=0x12345678;
  for(let i=0;i<4;i++){
    const changed=setSchemeContrast(word,i,0);
    assert.equal(getSchemeColorIndex(changed,i),4-i);
    for(let j=0;j<4;j++)assert.equal(getSchemeContrast(changed,j),j===i?0:8-j);
  }
});
