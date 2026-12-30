// The same D3G1 meshes drive the native controls and the local 3D preview.
// Coordinates use 1/128 mm, with Y pointing up and Z towards the viewer.
export type Orbit={yaw:number;pitch:number};
export type Framing={span:number;centerY:number;distance:number};
export const initialMini:Orbit={yaw:-31.47,pitch:24.17};
const vertexSource=`#version 300 es
layout(location=0) in vec3 position;
layout(location=1) in vec3 normal;
layout(location=2) in vec2 tags;
layout(location=3) in vec4 colorAO;
uniform mat3 basis;
uniform vec3 center;
uniform vec3 lens;
out vec3 N, pos;
out vec4 surface;
flat out ivec2 kind;
void main(){
  pos=basis*(position/128.0-center);
  N=basis*normal;
  kind=ivec2(tags);
  surface=colorAO;
  gl_Position=vec4(2.0*pos.xy/lens.xy,-pos.z/240.0,1.0-pos.z/lens.z);
}`;
const fragmentSource=`#version 300 es
precision highp float;
precision highp int;
in vec3 N, pos;
in vec4 surface;
flat in ivec2 kind;
uniform vec3 lens;
uniform bool online;
out vec4 pixel;
float power(vec3 n,vec3 key,float p){return pow(max(0.0,dot(n,normalize(key))),p);}
float noise(vec2 p){
  vec3 q=fract(vec3(p.xyx)*vec3(.1031,.1030,.0973));
  q+=dot(q,q.yzx+33.33);
  return fract((q.x+q.y)*q.z)-.5;
}
void main(){
  vec3 eye=normalize(vec3(0.,0.,lens.z)-pos);
  vec3 n=normalize(N);
  if(dot(n,eye)<0.)n=-n;
  vec3 base=surface.rgb;
  vec3 reflected=reflect(-eye,n);
  float lit=power(n,vec3(-.57,.79,.53),1.);
  float fill=power(n,vec3(.86,.43,.33),1.);
  float rim=pow(clamp(1.0-dot(n,eye),0.,1.),3.);
  float window=power(n,vec3(-.39,.51,.76),12.);
  float strip=power(n,vec3(.73,.28,.59),30.);
  float grain=noise(gl_FragCoord.xy);
  vec3 col;
  if(kind.y==6){
    // Wide overhead softbox, narrower vertical reflectors along the enclosure.
    float bands=.21*power(reflected,vec3(.73,-.24,.64),8.)+
                .18*power(reflected,vec3(-.94,-.28,-.35),5.)+
                .08*power(reflected,vec3(.95,.18,-.34),16.);
    float top=smoothstep(.15,.83,n.y);
    float grad=clamp(.5-(pos.x+.6*pos.y)/180.,0.,1.);
    float value=.47+.12*fill+.119*lit+.155*top+.10*grad+bands+.14*rim;
    col=vec3(.981,.993,1.018)*(value+.024*grain);
  }else if(kind.y==5){
    col=base*(.84+.16*lit);
    if(kind.x==10&&online)col=vec3(.68,1.,.88);
  }else if(kind.y==4){
    col=base*(.53+.37*lit);
  }else if(kind.y==3){
    col=base*(.64+.53*lit)+vec3(.68,.77,.91)*(.17*rim+.32*pow(window,5.)+.39*strip);
  }else if(kind.y==1){
    float shine=pow(.5+.5*cos(n.x*12.+1.6),4.);
    col=base*(.28+.67*lit+.24*fill+shine*.87+.28*rim);
  }else if(kind.y==2){
    col=base*(.55+.50*lit+.24*fill)+vec3(.135,.14,.157)*(.84*rim+.25*window)+.041*grain;
  }else{
    col=base*(.39+.47*lit+.24*fill)+vec3(.37,.39,.45)*(.39*window+.35*strip+.57*rim)+.020*grain;
  }
  pixel=vec4(col*surface.a,1.);
}`;

export function orbitRenderer(canvas:HTMLCanvasElement,data:ArrayBuffer){
 const header=new DataView(data);
 if(header.getUint32(0)!==0x44334731)throw Error('D3G header');
 const count=header.getUint32(4,true),triangles=header.getUint32(8,true);
 if(!count||!triangles||data.byteLength!==12+16*count+12*triangles)throw Error('D3G size');
 const gl=canvas.getContext('webgl2',{alpha:true,antialias:true,preserveDrawingBuffer:true,powerPreference:'low-power'});
 if(!gl)throw Error('WebGL2');
 const program=gl.createProgram();
 const vertices=gl.createBuffer(),indices=gl.createBuffer();
 if(!program||!vertices||!indices)throw Error('GPU');
 function dispose(){
   gl!.deleteBuffer(vertices);gl!.deleteBuffer(indices);gl!.deleteProgram(program);
 }
 try{
   for(const [type,source] of [[gl.VERTEX_SHADER,vertexSource],[gl.FRAGMENT_SHADER,fragmentSource]] as const){
     const shader=gl.createShader(type);
     if(!shader)throw Error('GL shader');
     gl.shaderSource(shader,source);gl.compileShader(shader);
     gl.attachShader(program,shader);gl.deleteShader(shader);
   }
   gl.linkProgram(program);
   if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program)||'shader');
   gl.useProgram(program);
   gl.bindBuffer(gl.ARRAY_BUFFER,vertices);
   gl.bufferData(gl.ARRAY_BUFFER,new Uint8Array(data,12,16*count),gl.STATIC_DRAW);
   gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,indices);
   gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,new Uint32Array(data,12+16*count),gl.STATIC_DRAW);
   for(const [i,n,type,norm,offset] of [
       [0,3,gl.SHORT,false,0],[1,3,gl.BYTE,true,6],[2,2,gl.UNSIGNED_BYTE,false,9],[3,4,gl.UNSIGNED_BYTE,true,11],
   ] as const){
     gl.enableVertexAttribArray(i);gl.vertexAttribPointer(i,n,type,norm,16,offset);
   }
   gl.enable(gl.DEPTH_TEST);
   const basis=gl.getUniformLocation(program,'basis'),lens=gl.getUniformLocation(program,'lens');
   const center=gl.getUniformLocation(program,'center'),status=gl.getUniformLocation(program,'online');
   function draw(angles:Orbit,online:boolean,frame?:Framing){
     const rad=Math.PI/180;
     const a=Math.sin(angles.yaw*rad),b=Math.cos(angles.yaw*rad);
     const s=Math.sin(angles.pitch*rad),c=Math.cos(angles.pitch*rad);
     const aspect=canvas.width/canvas.height;
     // Leave space for the corners when the computer is viewed from above.
     const width=129+84*(Math.abs(a)+Math.abs(b)-1);
     const span=frame?.span??Math.max(184,1.10*width,aspect*1.105*(50*c+width*Math.abs(s)));
     // Le pied est plus étroit que le capot. Vu par dessous, le bord proche
     // du capot est décalé par la perspective, surtout à trois quarts.
     const centerY=frame?.centerY??(24+Math.min(10,Math.max(0,-s)*24));
     gl!.viewport(0,0,canvas.width,canvas.height);
     gl!.clear(gl!.COLOR_BUFFER_BIT|gl!.DEPTH_BUFFER_BIT);
     gl!.uniform3f(center,0,centerY,0);
     gl!.uniform3f(lens,span,span/aspect,frame?.distance??713);
     gl!.uniform1i(status,online?1:0);
     gl!.uniformMatrix3fv(basis,false,[b,-a*s,a*c,0,c,s,-a,-b*s,b*c]);
     gl!.drawElements(gl!.TRIANGLES,triangles*3,gl!.UNSIGNED_INT,0);
   }
   return {draw,dispose};
 }catch(e){dispose();throw e}
}
