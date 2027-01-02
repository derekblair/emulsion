// A cat's eye in daylight, breathing and blinking once, with grown tabby fur.

mat _eye_cornea
  clear=1
  ior=1.368
  rough=.0014
  tint=rgb(.993,.997,.995)
  depth=6
  rank=2

mat _eye_tear
  clear=1
  ior=1.334
  rough=.0012
  tint=rgb(.996,.999,1)
  depth=10
  rank=3

mat _eye_void
  color=rgb(.0003,.0003,.0004)
  rough=.98
  spec=0

mat _cat_sclera
  q=p-(0,1.1,0)
  r=len((q.x,q.y,0))
  lb=smooth(.72,.94,r)*smooth(.38,.68,q.z)
  pk=smooth(.9,1.05,r)
  vn=smooth(.82,.96,ridge(q*11+1.4*sfbm(q*4,2),3))*smooth(.89,1.01,r)
  b=mix(rgb(.58,.53,.48),rgb(.46,.29,.26),pk*.48)
  b=mix(b,rgb(.4,.085,.08),vn*.42)
  color=mix(b,rgb(.012,.01,.009),lb*.96)
  sss=.32*(1-lb*.85)
  radius=(.13,.07,.04)
  rough=.3
  coat=1
  coatrough=.012+.006*fbm(q*12,2)

mat _cat_iris gape=.24
  q=p-(0,.925,0)
  u=q.x/.86
  v=q.y/.86
  r=len((u,v,0))
  a=angle((u,0,v))
  g=clamp(gape,.04,.85)
  h=mix(.55,.76,g)
  s=(v/h)^2
  rd=smooth(.28,.78,g)
  w=mix(g*(1-min(1,s)),g*sqrt(max(0,1-s)),rd)
  e=abs(u)-w+max(0,abs(v)-h)*.6
  wa=a+.11*sfbm((cos(a)*3,r*2.4,sin(a)*3),3)
  w1=smooth(.28,.02,crack((cos(wa)*6.5,r*2.8,sin(wa)*6.5)))
  w2=smooth(.32,.03,crack((cos(wa)*13+2.3,r*5.2,sin(wa)*13-1.7)))
  rad=ridge((cos(wa)*7.5,r*2.2,sin(wa)*7.5),3)
  vv=fbm((u*18,v*18,2.7),3)
  cr=smooth(.5,.8,fbm((cos(wa)*5.5+2.1,r*3.6,sin(wa)*5.5),3))*smooth(.14,.78,r)
  sp=smooth(.71,.82,fbm((u*6.8+1.3,v*6.8-2.1,3.2),3))*smooth(.16,.84,r)
  nr=smooth(.02,.34,e+.055*sfbm((cos(wa)*5,r*3,sin(wa)*5),2))
  out=mix(rgb(.125,.175,.03),rgb(.08,.145,.044),fbm((cos(wa)*3.2,r*2.2,sin(wa)*3.2),2))
  b=mix(rgb(.23,.115,.016),out,nr)
  b=mix(b,rgb(.26,.19,.04),w1*rad*.4*nr)
  b=mix(b,rgb(.07,.032,.009),sp*.82)
  sh=(.3+.48*rad+.34*w1+.22*w2)*(.62+.65*vv)*(1-.56*cr)
  rf=smooth(0,.034+.008*sin(v*42+u*28),e)
  lb=1-.95*smooth(.72,.97,r)
  color=mix(rgb(.018,.011,.006),b*sh*lb,rf)
  sss=.15
  radius=(.04,.032,.016)
  bump=(.022*rad+.018*w1+.01*w2+.008*vv-.02*cr)*rf
  rough=.5

mat _cat_haw
  q=p-(0,1.15,0)
  rm=smooth(-.92,-.82,q.x+.42*(q.y+.06)+.38*(q.y+.06)^2)
  b=mix(rgb(.2,.068,.072),rgb(.3,.12,.122),fbm(q*9,2))
  color=mix(b,rgb(.012,.01,.009),rm*.92)
  sss=.4*(1-rm*.8)
  radius=(.12,.06,.04)
  rough=.28
  coat=.82
  coatrough=.042
  bump=.0002*fbm(q*7,2)

mat _cat_lid lid=1
  q=p-(0,2.2,0)
  x=q.x
  l=clamp(lid,0,1)
  sp=1-(x-.02)^2
  yo=q.y-(.09*x+.055*sin(x*2.2-.45)-.1*(1-l))
  ou=max(0,sp)*(.82-.07*x)*l+min(0,sp)*(.55+.25*l)
  ol=-max(0,sp)*(.65+.05*x)*l-min(0,sp)*(.55+.25*l)
  d=min(ou-yo,yo-ol)
  gr=smooth(-.88,-1,x)*smooth(-1.28,-1.04,x)*smooth(.09,.02,abs(yo+.045*smooth(-.9,-1.24,x)))
  mg=max(smooth(-.28*l-.07,-.14*l-.03,d),gr)
  iw=max(smooth(-.084*l-.018,-.006,d),gr*.9)
  sk=mix(rgb(.036,.025,.018),rgb(.0035,.003,.0028),mg)
  color=sk*(.9+.2*fbm(q*22,3))
  rough=mix(.6,.22,mg)
  spec=mix(.5,.48,mg)
  coat=mix(.04,mix(.26,.94,iw),mg)
  coatrough=mix(.28,mix(.12,.02,iw),mg)
  ar=angle((x,0,q.y))
  cw=ridge((ar*34+1.1*sfbm(q*18,2),d*9,q.z*6),3)
  fw=fbm((ar*64,d*24,q.z*14),2)
  bump=(.003*cw+.0015*fw)*mg*(1-.18*iw)+.0014*fbm(q*26,2)*(1-mg)

mat _cat_eye_fur lid=1
  q=p-(0,2.2,0)
  x=q.x
  y=q.y
  l=clamp(lid,0,1)
  sp=1-(x-.02)^2
  yo=y-(.09*x+.055*sin(x*2.2-.45)-.1*(1-l))
  ou=max(0,sp)*(.82-.07*x)*l+min(0,sp)*(.55+.25*l)
  ol=-max(0,sp)*(.65+.05*x)*l-min(0,sp)*(.55+.25*l)
  dm=-min(ou-yo,yo-ol)
  u=uv.x
  g=uv.y
  h=id
  w=sfbm(q*1.35+1.7,3)*.38
  cb=.5+.5*sin((y*3.4-.9*x+w*2.4)*1.45)
  m1=smooth(.45,1.1,x)*max(0,1-((y+.06-.12*x)/.32)^2)^2
  m2=smooth(.65,1.35,x)*max(0,1-((y+.62-.06*x)/.3)^2)^2
  bm=smooth(.58,1.3,y)*(.5+.5*sin(x*4.8+w*1.6))
  er=smooth(.52,.1,dm)*(1-.36*smooth(-.85,-1.55,x))*(.55+.45*l)
  pr=smooth(.4,.08,dm)*smooth(.36,.74,hash(h*19.7+4.1))
  dk=clamp(max(smooth(.48,.78,cb)*smooth(.32,.95,dm),max(max(m1*.88,m2*.5),bm*.75))-er*.55,0,1)
  dk=clamp(dk+.15*sfbm(q*3.8+4.1,2),0,1)
  sd=step(.89,hash(h*37.1+2.3))*(1-pr*.85)
  ag=max(0,1-((u-.48-.18*(h-.5))/.36)^2)^2
  td=smooth(.64,.94,u)*(1-pr*.82)
  cr=rgb(.052,.038,.026)
  cf=mix(rgb(.32,.19,.078),rgb(.5,.335,.155),smooth(.12,.9,h))
  cc=mix(rgb(.4,.325,.22),rgb(.5,.43,.32),smooth(.18,.9,h))
  cd=mix(rgb(.012,.008,.005),rgb(.038,.02,.01),h)
  mt=mix(mix(cf,cc,clamp(er*.68+pr*.58,0,1)),cd,dk*.88*(1-pr*.7))
  gc=mix(cr,mt,smooth(.05,.28,u))
  gc=mix(gc,mt*1.24,ag*.42*(1-dk*.6))
  gc=mix(gc,cd,td*(.6+.34*dk)*(1-er*.45))
  wc=mix(rgb(.078,.058,.038),mt*.9,smooth(.1,.6,u))
  color=mix(mix(wc,gc,g),cd,sd*.88)
  ior=1.55
  medulla=mix(.28,.07,g)*(1-.48*dk)
  rough=mix(.42,.3,g)
  azimuth=.36
  shift=3

def _cat_ball gape=.24 look=0 rise=0
  g=clamp(gape,.04,.85)
  h=mix(.55,.76,g)
  rd=smooth(.28,.78,g)
  group turn -look tilt -rise,0 at 0,0,0
    solid 2.2,2.2,2.2 max(len(p-(0,1.1,0))-1.06,min(.858-len((p.x,p.y-1.1,0)),p.z-.52)) _cat_sclera at 0,-1.1,0
    solid 1.7,1.7,.08 max(len((p.x,p.y-.85,0))-.8,abs(p.z)-.025) _eye_void at 0,-.85,.5
    solid 1.85,1.85,.24 rmax(max(len((p.x,p.y-.925,0))-.855,max(p.z-(.052*(1-min(1,len((p.x/.855,(p.y-.925)/.855,0))^2))+.0035*sin(angle((p.x,0,p.y-.925))*11+len((p.x,p.y-.925,0))*3.5)+.0025*sin(angle((p.x,0,p.y-.925))*23-len((p.x,p.y-.925,0))*2.3)),-.038-p.z)),(mix(g*(1-min(1,((p.y-.925)/(.855*h))^2)),g*sqrt(max(0,1-((p.y-.925)/(.855*h))^2)),rd)-abs(p.x/.855)-max(0,abs((p.y-.925)/.855)-h)*.6)*.855,.016) _cat_iris gape g at 0,-.925,.6
    solid 2.3,2.3,2.6 max(len(p-(0,1.15,.36))-.9,.44-p.z) _eye_cornea at 0,-1.15,0

def _cat_surround lid=1
  ld=clamp(lid,0,1)
  he=-.86+.15*(1-ld)
  solid 2.3,2.3,2.3 max(abs(smin(len(p-(0,1.15,0))-1.072,len(p-(0,1.15,.36))-.916,.1))-.01,max(p.x+.42*(p.y-1.09)+.38*(p.y-1.09)^2-he,max(-1.08-p.x,max(abs(p.y-1.09)-.46,.28-p.z)))) _cat_haw at 0,-1.15,0
  tube -.76+1.56*u,.09*(-.76+1.56*u)+.055*sin((-.76+1.56*u)*2.2-.45)-.1*(1-ld)-max(0,1-(-.78+1.56*u)^2)*(.65+.05*(-.76+1.56*u))*ld+.012,.99-.24*(2*u-1)^2,.006+.013*(.5+.5*sin(u*23+1.2))*(.5+.5*cos(u*11-.4)) radius .018 _eye_tear seg 34
  ring=solid 6.8,4.4,2.8 rmax(max(smin(smin(len(p-(0,2.2,0))-1.19,len(p-(0,2.2,.36))-.99,.24),p.z-.56-.14*smooth(.45,1.65,p.y-2.2)+.05*smooth(-.85,-2.1,p.x)+.02*len((p.x,p.y-2.2,0))^2,.68)+.042*(1-ld)*max(0,1-abs(p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld)))/.05)^2*max(0,1-(p.x-.02)^2)-.038*(1-ld)*smooth(-.015,.075,p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld)))*max(0,1-((p.x-.02)/1.06)^2)+.038*smooth(-.88,-1,p.x)*smooth(-1.26,-1.04,p.x)*max(0,1-abs(p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.045*smooth(-.9,-1.24,p.x)-.1*(1-ld)))/.058)^2,max(1.066-len(p-(0,2.2,0)),.922-len(p-(0,2.2,.36)))-2.6*max(0,len((p.x,p.y-2.2,0))-.9)),min(max(0,1-(p.x-.02)^2)*(.82-.07*p.x)*ld+min(0,1-(p.x-.02)^2)*(.55+.25*ld)-(p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld))),p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld))+max(0,1-(p.x-.02)^2)*(.65+.05*p.x)*ld+min(0,1-(p.x-.02)^2)*(.55+.25*ld)),.038) _cat_lid lid ld at 0,-2.2,0
    fur _cat_eye_fur lid ld density 5400 guard .38 curl .16 where smooth(.074*ld+.025+.016*sfbm(p*3.5,2),.118*ld+.05+.016*sfbm(p*3.5,2),-min(max(0,1-(p.x-.02)^2)*(.82-.07*p.x)*ld+min(0,1-(p.x-.02)^2)*(.55+.25*ld)-(p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld))),p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.1*(1-ld))+max(0,1-(p.x-.02)^2)*(.65+.05*p.x)*ld+min(0,1-(p.x-.02)^2)*(.55+.25*ld)))*(1-smooth(-.88,-1.02,p.x)*smooth(-1.26,-1.04,p.x)*smooth(.08,.02,abs(p.y-2.2-(.09*p.x+.055*sin(p.x*2.2-.45)-.045*smooth(-.9,-1.24,p.x)-.1*(1-ld)))))*smooth(1.06,1.11,len(p-(0,2.2,0)))*smooth(-.1,.26,p.z)*smooth(0,.3,n.z) length (.15+.78*smooth(1.04,2.54,len((p.x-.02,(p.y-2.25)*1.28,0)))*(.64+.46*smooth(-.6,1.1,p.x)))*(.72+.56*id) thick .0042+.0026*smooth(1.04,1.94,len((p.x-.02,(p.y-2.25)*1.28,0))) lift .08+.11*smooth(1.04,2.09,len((p.x-.02,(p.y-2.25)*1.28,0))) clump .16+.38*smooth(1.12,2.04,len((p.x-.02,(p.y-2.25)*1.28,0))) lie (.9*smooth(-1.05,.15,p.x)-.35*smooth(-.85,-1.25,p.x)*smooth(1.39,1.04,len((p.x-.02,(p.y-2.25)*1.28,0)))+.22*p.x/(len((p.x,p.y-2.2,0))+.25)+.38*(hash(id*29.3+1.7)-.5)*smooth(1.39,1.02,len((p.x-.02,(p.y-2.25)*1.28,0))),.65*(p.y-2.2)/(len((p.x,p.y-2.2,0))+.3)*(1-.45*smooth(.35,1.6,p.x))+.52*smooth(-.55,-1.45,p.x)*smooth(-.2,.25,p.y-2.2)-.18*smooth(.55,1.8,p.x)*smooth(.35,-.45,p.y-2.2)+.34*(hash(id*43.1+5.3)-.5)*smooth(1.39,1.02,len((p.x-.02,(p.y-2.25)*1.28,0)))-1.65*(1-ld)*smooth(-.02,.05,p.y-2.2-(.09*p.x-.1*(1-ld)))*smooth(.42,.04,abs(p.y-2.2-(.09*p.x-.1*(1-ld)))),-.25)

def cateye gape=.24 look=0 rise=0 lid=1
  _cat_ball gape gape look look rise rise
  _cat_surround lid lid

void
shot 5s 100mm f14 ev100 5.35 from .18,60.08,13.4 to .2,60.07,13.38 on 0,60,0 focus 12.43
  light window left
  panel 700,520 nits 55 kelvin 6200 fade 1.5 hidden at 245,95,75 turn 66
  panel 180,300 nits 3800 kelvin 6400 fade 1 hidden at 165,88,-230 turn 135
  panel 280,260 nits 2400 kelvin 5400 fade 1 hidden at 140,-185,-145 tilt -55,0
  gape=.12+.012*sin(t*1.8)+.005*sin(t*4.1)
  gaze_x=2.5-5.5*ease(.98,1.04)+.35*sin(t*1.2)+.12*sin(t*2.7)
  gaze_y=.8+1.8*ease(.98,1.04)+.18*cos(t*1.5)
  breath=.025*sin(t*2.1)
  lids=1-ease(2.6,2.7)*(1-ease(2.74,2.95))
  cateye gape gape look gaze_x rise gaze_y lid lids at 0,60+breath,.008*sin(t*2.1-.5)
  sound birds far soft
