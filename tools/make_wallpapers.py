import numpy as np
from PIL import Image, ImageFilter
import os
W,H=1920,1080
rng=np.random.default_rng(7)
def hx(s): s=s.lstrip('#'); return np.array([int(s[i:i+2],16) for i in(0,2,4)],float)/255
X=np.linspace(0,1,W)[None,:]; Y=np.linspace(0,1,H)[:,None]
def grad(stops):
    ys=[s[0] for s in stops]; c=np.array([hx(s[1]) for s in stops])
    return np.stack([np.interp(Y[:,0],ys,c[:,k]) for k in range(3)],-1)[:,None,:].repeat(W,1)
def mix(a,b,t): return a*(1-t[...,None])+b*t[...,None]
def noise1(n,octs,seed,pers=.5):
    r=np.random.default_rng(seed); x=np.linspace(0,1,n); o=np.zeros(n); a=1;tot=0
    for k in octs:
        p=r.random(k+3); t=x*k; i=t.astype(int); f=t-i; f=f*f*f*(f*(f*6-15)+10)
        o+=a*(p[i]*(1-f)+p[i+1]*f); tot+=a; a*=pers
    return o/tot
def noise2(w,h,kx,ky,seed,oct=4):
    r=np.random.default_rng(seed); o=np.zeros((h,w));a=1;tot=0
    for _ in range(oct):
        g=r.random((ky+2,kx+2)).astype('f4')
        im=Image.fromarray(g).resize((int(w*(kx+2)/kx),int(h*(ky+2)/ky)),Image.BICUBIC)
        o+=a*np.asarray(im)[:h,:w]; tot+=a;a*=.5;kx*=2;ky*=2
    return o/tot
def glow(im,cx,cy,r,col,s,p=2.):
    d=np.sqrt(((X-cx)*W/H)**2+(Y-cy)**2)/r
    return 1-(1-im)*(1-np.clip(s*np.exp(-d**p),0,1)[...,None]*hx(col))
def disc(cx,cy,r): 
    d=np.sqrt(((X-cx)*W/H)**2+(Y-cy)**2)*H; return np.clip(r*H-d+.5,0,1)
def below(top): return np.clip(Y*H-top[None,:]*H+.5,0,1)
def save(n,im):
    im=np.clip(im,0,1)*255+rng.normal(0,1.1,(H,W,1)); im=Image.fromarray(np.clip(im,0,255).astype('u1'))
    d=r"D:\Sems 5\OS Lab\Project\kernel\art"; im.save(f'{d}/{n}.jpg',quality=88,subsampling=0); print(n,os.path.getsize(f'{d}/{n}.jpg'))
    im.resize((320,180),Image.LANCZOS).save(f'{d}/{n}-small.jpg',quality=88); return im
# 1 dunes
def dunes():
    im=grad([(0,'#2b1d4f'),(.22,'#6b2f6e'),(.40,'#d8566a'),(.53,'#ff9a5e'),(.62,'#ffd59a'),(1,'#ffd59a')])
    im=glow(im,.66,.50,.50,'#ffb070',.55,1.2); im=mix(im,np.ones_like(im)*hx('#fff3d6'),disc(.66,.47,.075)); im=glow(im,.66,.47,.13,'#ffe2a8',.5,1.4)
    n=noise2(W,H,3,14,5); band=np.clip((n-.52)*5,0,1)*np.clip(1-abs(Y-.25)/.2,0,1); im=mix(im,np.ones_like(im)*hx('#ffb3a0'),band*.35)
    cols=[('#e58a74','#c96a6c'),('#d46a55','#93405c'),('#b54a41','#5f2650'),('#7c2f3c','#2f1538')]
    for i,(l,d) in enumerate(cols):
        x=X[0]; base=.60+i*.095
        top=base+.045*np.sin(x*(5.2-i*.7)+i*2.1)+.022*np.sin(x*9.5+i*4.)+ .012*np.sin(x*17+i)
        a=below(top); dep=np.clip((Y-top[None,:])/(.17+.06*i),0,1)
        # crest line splits each dune into a lit and a shaded face
        wob=np.sin(x[None,:]*(7+i*1.5)+i*3+dep*2.6); lit=1/(1+np.exp(-wob*5))
        rip=.5+.5*np.sin((Y*H*.42*(1.25-i*.12)+14*np.sin(X*11+i)+26*np.sin(X*4.3+i*2))*(1/(1+dep*1.5)))
        c=mix(np.ones((H,W,3))*hx(d),np.ones((H,W,3))*hx(l),lit*(1-.55*dep)+rip*.06)
        rim=np.exp(-dep*38); c=mix(c,np.ones_like(c)*hx('#ffc28a'),np.clip(rim*.75*(lit*.6+.4),0,1)*np.ones_like(X)); im=mix(im,c,a)
    return im
def ridge(base,amp,seed,octs,pers=.5): return base-amp*(noise1(W,octs,seed,pers)-.5)*2
def lake():
    im=grad([(0,'#274b8f'),(.25,'#5d8fd0'),(.43,'#f2b8a8'),(.54,'#ffe3c0'),(1,'#ffe3c0')])
    im=glow(im,.34,.50,.45,'#ffd0a0',.6,1.3)
    n=noise2(W,H,4,16,21,5); cl=np.clip((n-.5)*4,0,1)*np.clip(1-abs(Y-.2)/.2,0,1); im=mix(im,np.ones_like(im)*hx('#ffe6dc'),cl*.55)
    hor=.64
    R=[(.43,.15,31,[4,9,20,44,90,200],.52,'#8fa4cf','#c7bdd4',1),(.50,.12,44,[5,11,25,60,120],.5,'#5b7ab0','#93a3c6',0),(.57,.07,52,[6,14,30,70],.5,'#35578a','#5f80a8',0)]
    for b,a,s,o,p,c1,c2,snow in R:
        t=ridge(b,a,s,o,p); m=below(t); dep=np.clip((Y-t[None,:])/.22,0,1)
        c=mix(np.ones((H,W,3))*hx(c1),np.ones((H,W,3))*hx(c2),dep)
        sl=np.gradient(np.convolve(np.pad(t,8,'edge'),np.ones(9)/9,'same')[8:-8])*W
        nn=noise2(W,H,60,40,s,4); face=np.clip(.5+sl[None,:]*.35+(nn-.5)*2.4,0,1)
        c=mix(c,c*.78,face*(1-dep)*.8)
        if snow:
            sn=np.clip((.115+.05*(nn-.5)*4-(Y-t[None,:])- .0)*18,0,1)*np.clip((.47-t[None,:])*14,0,1)
            c=mix(c,mix(np.ones((H,W,3))*hx('#fff1ea'),np.ones((H,W,3))*hx('#9db2dc'),face),sn)
        im=mix(im,c,m)
    # pines on the far shore
    t=np.full(W,hor-.004); r=np.random.default_rng(3); x=0
    while x<W:
        h=r.uniform(.018,.06)*(1.35-.9*np.exp(-((x/W-.42)/.22)**2)); w=h*H*.30; xs=np.arange(max(0,int(x-w)),min(W,int(x+w)+1))
        d=abs(xs-x)/w; saw=.12*((d*5)%1); t[xs]=np.minimum(t[xs],hor-h*np.clip(1-d+saw*d,0,1)); x+=r.uniform(5,15)
    im=mix(im,np.ones_like(im)*hx('#17324f'),below(t))
    hy=int(hor*H); refl=im[:hy][::-1]; out=im.copy()
    for y in range(hy,H):
        k=y-hy; s=min(int(k*1.06),hy-1); off=2.2*np.sin(k*.55)+ (k*.018)*np.sin(k*.21+1); xs=np.clip(np.arange(W)+off+ (k*.01)*np.sin(np.arange(W)*.02+k*.35),0,W-1).astype(int); out[y]=refl[s][xs]
    f=((Y-hor)/(1-hor)).clip(0,1); wat=out*.86; wat=mix(wat,np.ones_like(wat)*hx('#173a66'),f**1.3*.62*np.ones_like(X))
    im=mix(im,wat,(Y>=hor)*np.ones_like(X)); im=mix(im,np.ones_like(im)*hx('#ffe9d2'),np.exp(-((Y-hor)/.012)**2)*.35*np.ones_like(X))
    return im
def north():
    im=grad([(0,'#050b24'),(.35,'#0b2148'),(.62,'#15506a'),(1,'#15506a')])
    r=np.random.default_rng(11); st=np.zeros((H,W))
    for _ in range(1100):
        y,x=int(r.random()**1.3*H*.62),r.integers(2,W-2); b=r.random()**3; st[y,x]=max(st[y,x],.25+.75*b)
        if b>.5: st[y-1:y+2,x-1:x+2]=np.maximum(st[y-1:y+2,x-1:x+2],.35*b)
    im=1-(1-im)*(1-st[...,None]*.9)
    for j,(b,a,c1,c2,s) in enumerate([(.50,.10,'#3dffb0','#7a5cff',1.0),(.42,.13,'#35e6d8','#c44dff',.75),(.56,.06,'#9dffca','#2fb7ff',.6)]):
        x=X[0]; cur=b+a*np.sin(x*4.2+j*2.2)+a*.45*np.sin(x*9.3+j*1.3+1)+.015*np.sin(x*27+j)
        ray=noise1(W,[50,130,320],70+j,.6); ray=.35+1.1*np.clip(ray-.25,0,1)
        up=(cur[None,:]-Y); hgt=.17+.16*noise1(W,[6,14],90+j)
        e=np.where(up>0,np.exp(-up/hgt[None,:]),np.exp(up/.012))*ray[None,:]
        k=np.clip(up/(hgt[None,:]*2),0,1); c=mix(np.ones((H,W,3))*hx(c1),np.ones((H,W,3))*hx(c2),k)
        im=1-(1-im)*(1-np.clip(e*s*.72,0,1)[...,None]*c)
    hor=.74
    for b,a,s,o,c1,c2 in [(.655,.07,5,[5,12,28,64,140],'#24506f','#17384f'),(.70,.05,8,[4,10,24,60],'#12324b','#0c2439')]:
        t=ridge(b,a,s,o); m=below(t); dep=np.clip((Y-t[None,:])/.12,0,1); nn=noise2(W,H,70,45,s,3)
        c=mix(np.ones((H,W,3))*hx(c1),np.ones((H,W,3))*hx(c2),dep); c=mix(c,np.ones_like(c)*hx('#9fe6dc'),np.clip((nn-.45)*3,0,1)*np.exp(-dep*3)*.45); im=mix(im,c,m)
    hy=int(hor*H); out=im.copy()
    for y in range(hy,H):
        k=y-hy; xs=np.clip(np.arange(W)+3*np.sin(k*.5)+k*.02*np.sin(k*.17),0,W-1).astype(int); row=im[max(0,hy-1-int(k*2.1)),xs]; out[y]=row*.72
    im=np.where((Y>=hor)[...,None],out,im); b=np.asarray(Image.fromarray((np.clip(im[hy:],0,1)*255).astype('u1')).filter(ImageFilter.GaussianBlur(3)))/255.; im[hy:]=b*.9
    t=ridge(.955,.05,61,[3,7,16]); im=mix(im,np.ones_like(im)*hx('#081627'),below(t))
    return im
def lavender():
    im=grad([(0,'#4a3f9f'),(.25,'#a06cc8'),(.42,'#f59ab5'),(.52,'#ffd3a6'),(1,'#ffd3a6')])
    im=mix(im,np.ones_like(im)*hx('#fff4e6'),disc(.24,.40,.05)); im=glow(im,.24,.40,.35,'#ffcf9c',.55,1.2)
    n=noise2(W,H,3,11,77,5); cl=np.clip((n-.5)*4.5,0,1)*np.clip(1-abs(Y-.22)/.22,0,1); im=mix(im,np.ones_like(im)*hx('#ffc2cc'),cl*.6)
    for b,a,s,o,c in [(.50,.05,12,[3,7,15],'#b58ac6'),(.54,.04,15,[4,9],'#8c6bb6'),(.575,.03,18,[3,8],'#6a4f9c')]: im=mix(im,np.ones_like(im)*hx(c),below(ridge(b,a,s,o)))
    hor=.60; m=np.clip((Y-hor)*H,0,1)*np.ones_like(X); z=1/np.maximum(Y-hor+.018,1e-3)
    u=(X-.56)*W/H*z; row=.5+.5*np.cos(u*7.2); d=np.clip((Y-hor)/(1-hor),0,1)
    r=noise2(W,H,240,135,8,3); cl=np.clip(row**.8+(r-.5)*1.1*(.3+d),0,1)
    c=mix(np.ones((H,W,3))*hx('#3b2a63'),np.ones((H,W,3))*hx('#a56be0'),cl); c=mix(c,np.ones_like(c)*hx('#e9b6ff'),np.clip(cl-.62,0,1)*1.7*np.clip((r-.4)*3,0,1)); c=mix(c,np.ones_like(c)*hx('#f3b3c4'),np.exp(-d*9)*.65*np.ones_like(X)); c*= (1-.35*d**1.5)[...,None]
    im=mix(im,c,m)
    # a lone tree on the horizon
    tr=Image.new('L',(W,H),0); from PIL import ImageDraw; g=ImageDraw.Draw(tr); tx,ty=int(.74*W),int(hor*H)+6; g.polygon([(tx-7,ty),(tx+7,ty),(tx+4,ty-90),(tx-4,ty-90)],fill=255)
    r2=np.random.default_rng(5)
    for _ in range(420):
        an=r2.uniform(0,6.283);q=r2.random()**.5; x=tx+np.cos(an)*q*98;y=ty-150+np.sin(an)*q*72;s=r2.uniform(6,17);g.ellipse([x-s,y-s*.8,x+s,y+s*.8],fill=255)
    a=np.asarray(tr.filter(ImageFilter.GaussianBlur(.8)))/255.; tc=mix(np.ones((H,W,3))*hx('#3a2a66'),np.ones((H,W,3))*hx('#8a5a9e'),np.clip((.74-X)*18+.5+(.46-Y)*6,0,1)*1.); return mix(im,tc,a)
def silk():
    # folded sheets of glossy fabric, lit from the upper left
    im=grad([(0,'#0a1440'),(1,'#142a6e')]); im=glow(im,.75,.3,.7,'#3a6cff',.45,1.5)
    P=[('#1b3fb8','#58a6ff',.22),('#4a35c9','#9b7bff',.33),('#8a35c4','#f07be0',.45),('#d84a8c','#ffa07a',.58),('#ff7a4d','#ffd07a',.72)]
    for i,(d,l,b) in enumerate(P):
        x=X[0]; top=b+.30*(x-.5)*(-1)+.13*np.sin(x*3.6+i*.55)+.03*np.sin(x*7.5+i*1.1)+.06
        e=(Y-top[None,:]); a=below(top); sh=np.exp(-np.clip(-e,0,9)/.035)*(1-a)*.45; im=im*(1-sh[...,None])
        ph=e*9+x[None,:]*2.2+i+.8*np.sin(X*4+e*5); g=.5+.5*np.sin(ph); f=np.clip(g**1.5*.75+.35*np.exp(-np.clip(e,0,9)*16),0,1)
        c=mix(np.ones((H,W,3))*hx(d),np.ones((H,W,3))*hx(l),f); c=mix(c,np.ones_like(c),np.clip(np.exp(-np.clip(e,0,9)*130)*.55+np.clip(g-.93,0,1)*2.2,0,1)); im=mix(im,c,a)
    return im*(1-.25*np.clip((Y-.7)/.3,0,1))[...,None]
import sys
s=Image.new('RGB',(1940,1100))
for i,(n,f) in enumerate([('dunes',dunes),('lake',lake),('north',north),('lavender',lavender),('silk',silk)]):
    im=save(n,f()); s.paste(im.resize((640,360),Image.LANCZOS),((i%3)*648,(i//3)*368))
s.paste(Image.open('baked.png').convert('RGB'),(648*2-650+660,368)) if 0 else None
s.save('walls.png')
