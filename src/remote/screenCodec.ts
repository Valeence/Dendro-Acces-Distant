export type VideoCodec='h264'|'hevc';

// VideoToolbox sends Annex B, with parameter sets before the first IDR.
// The HEVC Main level and tier can change on each window resize. Read the
// profile_tier_level prefix of the actual SPS, including emulation prevention.
function hevc(data:Uint8Array){
  if((data[4]&0xfe)!==0x40)throw 'screen-protocol'; // VPS
  const end=Math.min(data.length-5,65536+4);
  let i=6;
  for(;i<end;i++){
    if(data[i]===0&&data[i+1]===0&&data[i+2]===0&&data[i+3]===1)break;
  }
  if(i>=end||(data[i+4]&0xfe)!==0x42||(data[i+5]&7)===0)throw 'screen-protocol';
  const p:number[]=[];
  for(i+=6;i<data.length&&p.length<13;i++){
    if(data[i-1]===0&&data[i-2]===0){
      if(data[i]===3)continue;
      if(data[i]<3)throw 'screen-protocol';
    }
    p.push(data[i]);
  }
  if(p.length!==13||!p[12])throw 'screen-protocol';
  const profile=['','A','B','C'][p[1]>>6]+(p[1]&31);
  // The codec string numbers compatibility flags in reverse bit order.
  let compatible=0;
  for(let n=0;n<32;n++)if(p[2+(n>>3)]&(0x80>>(n&7)))compatible+=2**n;
  const tier=(p[1]&32?'H':'L')+p[12];
  const flags=p.slice(6,12);
  while(flags[flags.length-1]===0)flags.pop();
  return ['hev1',profile,compatible.toString(16),tier,
    ...flags.map(v=>v.toString(16).padStart(2,'0').toUpperCase())].join('.');
}

export function codecName(data:Uint8Array,codec:VideoCodec='h264'){
  if(data.length<9||data[0]||data[1]||data[2]||data[3]!==1)throw 'screen-protocol';
  if(codec==='hevc')return hevc(data);
  if(codec!=='h264'||(data[4]&31)!==7)throw 'screen-protocol';
  return 'avc1.'+Array.from(data.subarray(5,8),v=>v.toString(16).padStart(2,'0')).join('');
}

// Check the decoder before asking macOS to move any windows. The real
// stream still supplies its own profile, tier, dimensions and level.
export async function supportsHEVC(){
  try{
    const result=await VideoDecoder.isConfigSupported({
      codec:'hev1.1.6.L120.B0',codedWidth:1920,codedHeight:1080,
      optimizeForLatency:true,hardwareAcceleration:'prefer-hardware',
    });
    return !!result.supported;
  }catch{return false}
}
