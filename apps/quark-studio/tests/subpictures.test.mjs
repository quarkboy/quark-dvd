import assert from "node:assert/strict";
import { after,test } from "node:test";
import { createServer } from "vite";

const vite=await createServer({configFile:false,optimizeDeps:{noDiscovery:true,include:[]},server:{middlewareMode:true,hmr:false}});
after(()=>vite.close());
const {newCue,parseAss,parseSrt,readRecipe,resolveCueOverlaps,wrapSubtitleLines}=await vite.ssrLoadModule("/src/domain/subpictureCues.ts");
const {DEFAULT_PGC_CLUT,ycbcrToCssHex,cssHexToYcbcr,getSchemeColorIndex,getSchemeContrast,setSchemeContrast}=await vite.ssrLoadModule("/src/domain/clut.ts");

test("wrapSubtitleLines and resolveCueOverlaps handle long lines and overlapping cues",()=>{
  const wrapped=wrapSubtitleLines(["This is a long subtitle line that must wrap cleanly"],180,(s)=>s.length*10);
  assert.ok(wrapped.length>=3);
  assert.ok(wrapped.every((l)=>l.length*10<=180));

  const a={...newCue(0),endTicks:200_000,text:"First"};
  const b={...newCue(150_000),endTicks:300_000,text:"Second"};
  const c={...newCue(150_000),endTicks:320_000,text:"Simultaneous"};
  const res=resolveCueOverlaps([b,a,c]);
  assert.equal(res.adjusted,2);
  assert.equal(res.cues.length,2);
  assert.equal(res.cues[0].endTicks,150_000);
  assert.equal(res.cues[1].text,"Second\nSimultaneous");
  assert.equal(res.cues[1].endTicks,320_000);
});

test("ASS and SSA import preserves commas, line breaks, timestamps, and top alignment",()=>{
  const ass=[
    "[Script Info]",
    "Title: Test",
    "[Events]",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
    "Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Ignored comment",
    "Dialogue: 0,0:00:01.25,0:00:03.50,Default,,0,0,0,,{\\i1}Hello, world!{\\i0}\\NSecond line",
    "Dialogue: 0,0:00:04.00,0:00:05.00,Top,,0,0,0,,{\\an8}Sign text",
    "Dialogue: 0,0:00:05.00,0:00:06.00,Draw,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}",
  ].join("\n");
  const cues=parseAss(ass);
  assert.equal(cues.length,2);
  assert.equal(cues[0].startTicks,1250*90);
  assert.equal(cues[0].endTicks,3500*90);
  assert.equal(cues[0].text,"Hello, world!\nSecond line");
  assert.equal(cues[0].y,380);
  assert.equal(cues[1].text,"Sign text");
  assert.equal(cues[1].y,48);
});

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
