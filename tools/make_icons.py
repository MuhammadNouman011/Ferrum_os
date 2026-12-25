# Renders the chosen SVGs to 96x96 RGBA and packs them into one file.
import subprocess,os,re
from PIL import Image
import numpy as np
EDGE=r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
term='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="6" y1="3" x2="24" y2="30" gradientUnits="userSpaceOnUse"><stop stop-color="#5b6479"/><stop offset="1" stop-color="#232838"/></linearGradient><linearGradient id="b" x1="0" y1="3" x2="0" y2="10" gradientUnits="userSpaceOnUse"><stop stop-color="#c3cbdc"/><stop offset="1" stop-color="#8f9ab3"/></linearGradient><linearGradient id="g" x1="7" y1="13" x2="14" y2="24" gradientUnits="userSpaceOnUse"><stop stop-color="#7dffb5"/><stop offset="1" stop-color="#19c37d"/></linearGradient></defs><rect x="2" y="3.5" width="28" height="25" rx="4.5" fill="url(#a)"/><path d="M2 8a4.500 4.500 0 0 1 4.500-4.500h19A4.500 4.500 0 0 1 30 8v1.500H2z" fill="url(#b)"/><circle cx="6.300" cy="6.500" r="1.100" fill="#ff6b6b"/><circle cx="9.800" cy="6.500" r="1.100" fill="#ffc84a"/><circle cx="13.300" cy="6.500" r="1.100" fill="#3ad17c"/><path d="m7.800 14 4.700 4.300-4.700 4.300" fill="none" stroke="url(#g)" stroke-width="2.600" stroke-linecap="round" stroke-linejoin="round"/><path d="M15.500 23h7.500" stroke="#fff" stroke-width="2.600" stroke-linecap="round"/><rect x="2.500" y="4" width="27" height="24" rx="4" fill="none" stroke="#fff" stroke-opacity=".22"/></svg>'''
keys=''
for r in range(4):
    for c in range(4):
        if r==3 and c==3: continue
        h=2.9; x=6.6+c*4.95; y=12.9+r*3.95
        col='url(#o)' if c==3 else 'url(#k)'
        if c==3 and r==2: h=6.85
        keys+=f'<rect x="{x:.2f}" y="{y:.2f}" width="3.9" height="{h}" rx="1.1" fill="{col}"/>'
calc=f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="6" y1="2" x2="26" y2="30" gradientUnits="userSpaceOnUse"><stop stop-color="#4fb4ff"/><stop offset="1" stop-color="#2a5fe0"/></linearGradient><linearGradient id="s" x1="6" y1="4" x2="26" y2="11" gradientUnits="userSpaceOnUse"><stop stop-color="#eafcff"/><stop offset="1" stop-color="#a6dcff"/></linearGradient><linearGradient id="k" x1="0" y1="12" x2="0" y2="28" gradientUnits="userSpaceOnUse"><stop stop-color="#fff"/><stop offset="1" stop-color="#cfe0ff"/></linearGradient><linearGradient id="o" x1="0" y1="12" x2="0" y2="28" gradientUnits="userSpaceOnUse"><stop stop-color="#ffd257"/><stop offset="1" stop-color="#ff8a3d"/></linearGradient></defs><rect x="4" y="1.5" width="24" height="29" rx="4.5" fill="url(#a)"/><rect x="6.6" y="4.300" width="18.8" height="6.400" rx="1.8" fill="url(#s)"/><path d="M17 7.500h5.800" stroke="#2a5fe0" stroke-width="1.600" stroke-linecap="round"/>{keys}</svg>'''
fe='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="5" y1="2" x2="27" y2="30" gradientUnits="userSpaceOnUse"><stop stop-color="#ffc05c"/><stop offset=".5" stop-color="#ff7a35"/><stop offset="1" stop-color="#c92f2f"/></linearGradient></defs><path d="M14 2.300a4 4 0 0 1 4 0l8.500 4.900a4 4 0 0 1 2 3.500v10.600a4 4 0 0 1-2 3.500L18 29.700a4 4 0 0 1-4 0l-8.500-4.900a4 4 0 0 1-2-3.500V10.700a4 4 0 0 1 2-3.500z" fill="url(#a)"/><path d="M14.300 3.300a3.400 3.400 0 0 1 3.400 0l8.400 4.900a3.400 3.400 0 0 1 1.700 3" fill="none" stroke="#fff" stroke-opacity=".5"/><g fill="none" stroke="#fff" stroke-width="2.700" stroke-linecap="round" stroke-linejoin="round"><path d="M14.200 10.800H9.500v10.700M9.500 16h4"/><path d="M17.300 17.700h5.500c0-2-1-3.300-2.700-3.300-1.800 0-2.900 1.400-2.900 3.600 0 2.300 1.200 3.600 3.100 3.600 1 0 1.700-.3 2.200-.8"/></g></svg>'''
xo='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="3" y1="3" x2="18" y2="18" gradientUnits="userSpaceOnUse"><stop stop-color="#ffc05c"/><stop offset="1" stop-color="#ff5a3c"/></linearGradient><linearGradient id="b" x1="14" y1="14" x2="29" y2="29" gradientUnits="userSpaceOnUse"><stop stop-color="#62dcff"/><stop offset="1" stop-color="#3c6cf0"/></linearGradient></defs><path d="m5 5 10 10M15 5 5 15" stroke="url(#a)" stroke-width="4.600" stroke-linecap="round"/><circle cx="21.700" cy="21.700" r="5.700" fill="none" stroke="url(#b)" stroke-width="4.400"/></svg>'''
cards='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="4" y1="6" x2="18" y2="28" gradientUnits="userSpaceOnUse"><stop stop-color="#b07bff"/><stop offset="1" stop-color="#5b3be0"/></linearGradient><linearGradient id="b" x1="14" y1="4" x2="28" y2="28" gradientUnits="userSpaceOnUse"><stop stop-color="#fff"/><stop offset="1" stop-color="#d7ddf5"/></linearGradient><linearGradient id="s" x1="16" y1="9" x2="25" y2="23" gradientUnits="userSpaceOnUse"><stop stop-color="#ffd257"/><stop offset="1" stop-color="#ff7a35"/></linearGradient></defs><rect x="4" y="5" width="15" height="21" rx="3" transform="rotate(-12 11 15)" fill="url(#a)"/><rect x="13" y="6" width="15" height="21" rx="3" transform="rotate(9 20 16)" fill="url(#b)"/><path d="m20.600 10.800 1.700 3.700 4 .5-3 2.800.8 4-3.500-2-3.600 2 .8-4-3-2.800 4.100-.5z" fill="url(#s)"/></svg>'''
chat='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="3" y1="4" x2="22" y2="24" gradientUnits="userSpaceOnUse"><stop stop-color="#5fe0c1"/><stop offset="1" stop-color="#1b9e8a"/></linearGradient><linearGradient id="b" x1="12" y1="10" x2="29" y2="29" gradientUnits="userSpaceOnUse"><stop stop-color="#ffd27a"/><stop offset="1" stop-color="#ff8a3d"/></linearGradient></defs><path d="M7 4h11a5 5 0 0 1 5 5v5a5 5 0 0 1-5 5h-7l-4.500 3.800c-.600.500-1.500.100-1.500-.700V18.700A5 5 0 0 1 2 14V9a5 5 0 0 1 5-5z" fill="url(#a)"/><path d="M15 12h10a5 5 0 0 1 5 5v4.500a5 5 0 0 1-3 4.600v3c0 .700-.800 1.100-1.400.700L21.300 26.500H15a5 5 0 0 1-5-5V17a5 5 0 0 1 5-5z" fill="url(#b)"/><circle cx="16" cy="19.300" r="1.300" fill="#fff"/><circle cx="20" cy="19.300" r="1.300" fill="#fff"/><circle cx="24" cy="19.300" r="1.300" fill="#fff"/></svg>'''
music='''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="a" x1="4" y1="2" x2="28" y2="30" gradientUnits="userSpaceOnUse"><stop stop-color="#ff7ab6"/><stop offset=".55" stop-color="#d6409f"/><stop offset="1" stop-color="#6b2bd6"/></linearGradient><linearGradient id="n" x1="10" y1="7" x2="22" y2="26" gradientUnits="userSpaceOnUse"><stop stop-color="#fff"/><stop offset="1" stop-color="#ffe1f1"/></linearGradient></defs><rect x="2" y="2" width="28" height="28" rx="7" fill="url(#a)"/><rect x="2.500" y="2.500" width="27" height="27" rx="6.500" fill="none" stroke="#fff" stroke-opacity=".25"/><path d="M12.500 21.300V10.200a1 1 0 0 1 .8-1l8.500-1.900a1 1 0 0 1 1.200 1v10.900" fill="none" stroke="url(#n)" stroke-width="2.200" stroke-linejoin="round"/><path d="M12.500 13.300l10.500-2.300" stroke="url(#n)" stroke-width="2.200"/><ellipse cx="10" cy="21.800" rx="3.300" ry="2.700" fill="url(#n)"/><ellipse cx="20.500" cy="19.600" rx="3.300" ry="2.700" fill="url(#n)"/></svg>'''
f=lambda n:open(f'svg/{n}.svg',encoding='utf-8').read()
ICONS=[('Terminal',term,''),('Files',f('e-file-folder'),''),('Monitor',f('c-gauge-32'),''),('Notes',f('e-memo'),''),('Calculator',calc,''),('Paint',f('e-artist-palette'),''),
('Games',f('e-video-game'),'brightness(1.75) saturate(1.15)'),('Settings',f('e-gear'),''),('About',fe,''),('TaskManager',f('c-text-bullet-list-square-48'),''),('Lab',f('e-alembic'),''),('Browser',f('c-globe-24'),''),
('Assistant',f('e-robot'),''),('Security',f('e-shield'),''),('Network',f('c-wifi-24'),''),('Clock',f('e-alarm-clock'),''),('Weather',f('e-sun-behind-cloud'),''),
('Ember',f('e-fire'),''),('Brick',f('e-brick'),''),('Snake',f('e-snake'),''),('Rocket',f('e-rocket'),''),('Xo',xo,''),('Cards',cards,''),
('Sun',f('e-sun'),''),('Moon',f('e-crescent-moon'),''),('Cloud',f('e-cloud'),''),('Fog',f('e-fog'),''),('Rain',f('e-cloud-with-rain'),''),('Snow',f('e-snowflake'),''),('Storm',f('e-cloud-with-lightning-and-rain'),'brightness(1.3)'),('Music',music,''),('Chat',chat,'')]
S=96;K=4
html='<body style="margin:0;background:transparent">'
for i,(n,svg,flt) in enumerate(ICONS):
    open(f'svg/z{i}.svg','w',encoding='utf-8').write(svg)
    html+=f'<img src="svg/z{i}.svg" style="position:absolute;left:{(i%6)*S*K}px;top:{(i//6)*S*K}px;width:{S*K}px;height:{S*K}px;filter:{flt or "none"}">'
open('bake.html','w').write(html)
out=os.path.abspath('bake.png')
subprocess.run([EDGE,'--headless=new','--user-data-dir='+os.path.join(os.environ['TEMP'],'ferrum-ico'),'--default-background-color=00000000',f'--window-size={6*S*K},{5*S*K+200}','--screenshot='+out,'file:///'+os.path.abspath('bake.html').replace('\\','/')],capture_output=True)
im=np.asarray(Image.open(out).convert('RGBA')).astype(float)
data=b'';sheet=Image.new('RGBA',(10*110,3*110),(45,48,60,255))
for i in range(len(ICONS)):
    y,x=(i//6)*S*K,(i%6)*S*K
    t=im[y:y+S*K,x:x+S*K].copy(); a=t[...,3:]/255; t[...,:3]*=a
    # crop to a common optical margin, then resample premultiplied
    ys,xs=np.where(t[...,3]>8); x0,x1,y0,y1=xs.min(),xs.max()+1,ys.min(),ys.max()+1
    side=int(max(x1-x0,y1-y0)*1.04); cx,cy=(x0+x1)//2,(y0+y1)//2
    P=np.zeros((side,side,4)); ox,oy=side//2-cx,side//2-cy
    P[y0+oy:y1+oy,x0+ox:x1+ox]=t[y0:y1,x0:x1]
    ch=[np.asarray(Image.fromarray(P[...,k].astype('f4')).resize((S,S),Image.LANCZOS)) for k in range(4)]
    q=np.clip(np.stack(ch,-1),0,255); q[...,:3]=np.minimum(q[...,:3],q[...,3:]); q=q.round().astype('u1')
    data+=q.tobytes()
    u=q.astype(float);al=np.maximum(u[...,3:],1)/255;u[...,:3]=np.clip(u[...,:3]/al,0,255)
    g=Image.fromarray(u.astype('u1'),'RGBA');sheet.alpha_composite(g,((i%10)*110+7,(i//10)*110+7))
d=r"D:\Sems 5\OS Lab\Project\kernel\art";os.makedirs(d,exist_ok=True)
open(d+r'\icons.rgba','wb').write(data);print(len(ICONS),len(data));sheet.save('baked.png')
