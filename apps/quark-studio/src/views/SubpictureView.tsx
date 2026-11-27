import { createPortal } from "react-dom";
import { Modal } from "../ui/primitives";
import { useLayoutEffect, useRef, useState, type MutableRefObject } from "react";
import { callBridge } from "../api/tauriClient";
import { DEFAULT_PGC_CLUT, type QuarkProject } from "../api/quark";
import { newCue, parseSrt, rasterCue, readRecipe, type Cue } from "../domain/subpictureCues";
import { OverlayRaster, type ProofFrame } from "../components/OverlayRaster";
import "./Subpictures.css";

interface Props {guard:MutableRefObject<((action:()=>void)=>void)|null>;project:QuarkProject;onChangeProject:(p:QuarkProject)=>void;
  onBrowse:(title:string,mode:"file"|"dir",initial:string,pick:(p:string)=>void)=>void;}

export function SubpictureView({project,onChangeProject,onBrowse,guard}:Props) {
  const [cues,setCues]=useState<Cue[]>([newCue()]);
  const [index,setIndex]=useState(0);
  const [time,setTime]=useState(0);
  const [source,setSource]=useState("");
  const [output,setOutput]=useState("");
  const [title,setTitle]=useState("");
  const [frame,setFrame]=useState<ProofFrame>();
  const [message,setMessage]=useState("");
  const [busy,setBusy]=useState(false);
  const [saved,setSaved]=useState(()=>JSON.stringify(cues));
  const [pending,setPending]=useState<(()=>void)|null>(null);
  const latest=useRef(project);
  latest.current=project;
  const deferred=useRef<(()=>void)|null>(null);
  const dirty=JSON.stringify(cues)!==saved;
  const update=project.assets.some(a=>a.category==="subp" && a.path===output) || project.titles.some(t=>t.subtitleTracks.some(s=>s.path===output && !!output));
  useLayoutEffect(()=>{
    guard.current=action=>{if(busy) deferred.current=action; else if(dirty)setPending(()=>action);else action();};
    if(!busy && deferred.current){const action=deferred.current;deferred.current=null;guard.current(action);}
    return ()=>{guard.current=null;};
  },[guard,dirty,busy]);
  async function saveSource(){
    if(!source.toLowerCase().endsWith(".qspu.json")) throw Error("Choose an editable .qspu.json filename.");
    await callBridge("save_project_file",{path:source,content:JSON.stringify({version:1,cues},null,2)});
    setSaved(JSON.stringify(cues));setMessage("Saved editable subtitle source.");
  }
  const cue=cues[index],standard=project.settings.standard;
  const clut=project.titles.find(t=>t.id===title)?.clut??DEFAULT_PGC_CLUT;
  const select=(i:number)=>{setIndex(i);setTime(cues[i].startTicks/90);setFrame(undefined);setMessage("");};
  function change(delta:Partial<Cue>){setCues(cues.map((c,i)=>i===index?{...c,...delta}:c));setFrame(undefined);setMessage("");}
  async function run(f:()=>Promise<void>){setBusy(true);setMessage("");try{await f();}catch(e){setMessage(String(e));}finally{setBusy(false);}}
  function open(p:string){void run(async()=>{
    const result=await callBridge<{cues?:Cue[];content?:string}>("read_subpicture_source",{path:p,standard});
    let next:Cue[];
    if(result.cues) next=readRecipe(result.cues);
    else if(/\.srt$/i.test(p))next=parseSrt(result.content??"");
    else {const doc=JSON.parse(result.content??"");if(doc.version!==1)throw Error("Unsupported subpicture source version");next=readRecipe(doc.cues);}
    setSaved(JSON.stringify(next));setCues(next);setIndex(0);setTime(next[0].startTicks/90);setFrame(undefined);
    const stem=p.replace(/(?:\.qspu\.json|\.[^.]+)$/i,"");
    setSource(stem+".qspu.json");setOutput(stem+".sup");
  });}
  function prepare(publish:boolean){void run(async()=>{
    if(publish && title && !project.titles.find(t=>t.id===title)?.subtitleTracks.some(t=>t.path===output) && (project.titles.find(t=>t.id===title)?.subtitleTracks.length??0)>=32)throw Error("This title already has 32 subtitle tracks");
    const payload={standard,cues:(publish?cues:[cue]).map((c,i)=>{try{return rasterCue(c);}catch(e){throw Error("Cue "+(publish?i+1:index+1)+": "+String(e));}}),clut,ticks:Math.round(time*90)};
    if(!publish){setFrame(await callBridge<ProofFrame>("prepare_subpictures",payload));return;}
    const {bytes}=await callBridge<{bytes:number}>("prepare_subpictures",{...payload,output,update});
    if(latest.current!==project)throw Error("The project changed during preparation. The subtitle track was saved to "+output);
    const name=output.split(/[\\/]/).pop()||output;
    const existing=project.assets.find(a=>a.path===output);
    const assets=existing ? project.assets.map(a=>a===existing?{...a,size:bytes,probe:undefined}:a) : [...project.assets,{id:crypto.randomUUID(),category:"subp" as const,name,path:output,size:bytes}];
    const titles=project.titles.map(t=>t.id===title && !t.subtitleTracks.some(s=>s.path===output)?{...t,subtitleTracks:[...t.subtitleTracks,{path:output,label:name,language:project.settings.defaultLanguage||""}]}:t);
    onChangeProject({...project,assets,titles});setMessage("Prepared "+cues.length+" cues and added "+name+" to the Asset Library.");
  });}
  return <section className="card spu-workspace"><h2>Subtitle preparation</h2>{dirty && <span>Unsaved cue changes</span>}
    {pending && createPortal(<Modal title="Unsaved subtitle edits" onClose={()=>{if(!busy)setPending(null);}}><p>Save the edited cues before continuing?</p><label>Editable source file<input value={source} onChange={e=>setSource(e.target.value)} placeholder="subtitles.qspu.json"/></label><div className="build-actions"><button disabled={busy || !source.toLowerCase().endsWith(".qspu.json")} onClick={()=>void run(async()=>{await saveSource();setPending(null);pending();})}>Save and continue</button><button disabled={busy} onClick={()=>{setPending(null);pending();}}>Discard and continue</button><button disabled={busy} onClick={()=>setPending(null)}>Cancel</button></div>{message && <p role="status">{message}</p>}</Modal>,document.body)}
    <fieldset disabled={busy} className="spu-workspace"><div className="spu-controls">
      <button onClick={()=>onBrowse("Open subtitle source (.srt, .sst, .son, .qspu.json)","file",source||".",p=>guard.current?.(()=>open(p)))}>Open source…</button>
      <label>Editable source file<input value={source} placeholder="subtitles.qspu.json" onChange={e=>setSource(e.target.value)}/></label>
      <button disabled={!source.toLowerCase().endsWith(".qspu.json")} onClick={()=>void run(saveSource)}>Save source</button></div>
    <div className="spu-editor"><div><h3>Cues</h3><div className="spu-cues">{cues.map((c,i)=><button key={i} aria-pressed={index===i} onClick={()=>select(i)}>
      {i+1} · {(c.startTicks/90000).toFixed(2)} s · {c.image.split(/[\\/]/).pop()||c.text.slice(0,32)||"Empty cue"}</button>)}</div>
      <button onClick={()=>{const c=newCue(cues[cues.length-1].endTicks);setCues([...cues,c]);setIndex(cues.length);setTime(c.startTicks/90);setFrame(undefined);}}>Add cue</button>
      <button disabled={cues.length<=1} onClick={()=>{const next=cues.filter((_,i)=>i!==index);const i=Math.min(index,next.length-1);
        setCues(next);setIndex(i);setTime(next[i].startTicks/90);setFrame(undefined);}}>Remove cue</button></div>
    <div className="spu-workspace"><div className="spu-controls">
      {(["startTicks","endTicks"] as const).map(k=><label key={k}>{k==="startTicks"?"Start":"End"} (ms)<input type="number" min={0} step="any" value={cue[k]/90} onChange={e=>change({[k]:Math.round(+e.target.value*90)})}/></label>)}
      <label><input type="checkbox" checked={cue.forced} onChange={e=>change({forced:e.target.checked})}/>Forced display</label></div>
      <label>Subtitle text<textarea value={cue.text} disabled={!!cue.image} rows={3} onChange={e=>change({text:e.target.value})}/></label>
      <div className="spu-controls"><label>Bitmap artwork<input placeholder="Optional PNG or BMP" value={cue.image} onChange={e=>change({image:e.target.value})}/></label>
        <button onClick={()=>onBrowse("Choose cue artwork","file",cue.image||".",p=>change({image:p}))}>Browse…</button></div>
      <div className="spu-controls">{(["x","y","fontSize"] as const).map(k=><label key={k}>{k==="fontSize"?"Text size (px)":k.toUpperCase()+" (px)"}<input type="number" min={0} value={cue[k]} onChange={e=>change({[k]:+e.target.value})}/></label>)}</div>
      <div className="spu-controls">{(["colors","alpha"] as const).map(k=><label key={k}>{k==="colors"?"Palette indices":"Opacity"} (codes 3, 2, 1, 0)<input maxLength={4} value={cue[k]} onChange={e=>change({[k]:e.target.value})}/></label>)}</div>
    </div></div>
    <div className="spu-controls"><label>Destination and proof palette<select value={title} onChange={e=>{setTitle(e.target.value);setFrame(undefined);}}>
      <option value="">Asset Library only · default palette</option>{project.titles.map(t=><option key={t.id} value={t.id}>{t.name}</option>)}</select></label>
      <label>Proof time (ms)<input type="number" step="any" min={0} value={time} onChange={e=>{setTime(+e.target.value);setFrame(undefined);}}/></label>
      <button onClick={()=>prepare(false)}>Proof selected cue</button></div>
      {frame && <><OverlayRaster frame={frame} height={standard==="PAL"?576:480}/><output>{frame.dataUrl?`${frame.width} × ${frame.height} at (${frame.x}, ${frame.y})`:"Cue is hidden at this time."}</output></>}
    <div className="spu-controls"><label>Prepared .sup file<input value={output} onChange={e=>setOutput(e.target.value)} placeholder="/project/assets/subtitles.sup"/></label>
      <button onClick={()=>onBrowse("Choose output directory","dir",".",p=>setOutput(p.replace(/[\\/]+$/,"")+"/subtitles.sup"))}>Directory…</button>
      <button className="primary" disabled={!output} onClick={()=>prepare(true)}>{update?"Update prepared track":"Prepare subtitle track"}</button></div>
    </fieldset>{message&&<p role="status">{message}</p>}</section>;
}
