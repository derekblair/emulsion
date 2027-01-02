// Default animal coat tinted by `color`, with agouti banding and medulla.
mat _fur color=rgb(.48,.31,.16) tips=.45
  ior=1.55
  shift=3
  azimuth=.32
  u=clamp(uv.x,0,1)
  g=clamp(uv.y,0,1)
  h=hash(id*17+3)
  h2=hash(id*41+11)
  luma=color.x*.2126+color.y*.7152+color.z*.0722
  root_c=color*(.32+.28*smooth(.35,.85,luma))
  mid_c=color*(.80+.40*h)
  tip_c=mix(mid_c,color*.18,clamp(tips,0,1)*(1-.75*smooth(.45,.90,luma)))
  band_lo=.20+.14*(h-.5)
  band_hi=.74+.12*(h2-.5)
  mid=smooth(band_lo-.12,band_lo+.08,u)
  tip=smooth(band_hi-.05,.96,u)
  guard_c=mix(mix(root_c,mid_c,mid),tip_c,tip)
  under_c=color*(.52+.46*smooth(0,.75,u))*(.88+.24*h2)
  color=mix(under_c,guard_c,g)
  rough=mix(.38,.24,g)
  medulla=mix(.66,.40,g)*smooth(.02,.28,luma)*(1-.72*smooth(.82,1,u))

// Mackerel tabby coat with agouti bands and flowing stripes.
mat tabby color=rgb(.52,.34,.16) stripes=rgb(.032,.020,.014)
  ior=1.55
  shift=3.2
  azimuth=.32
  u=clamp(uv.x,0,1)
  g=clamp(uv.y,0,1)
  h=hash(id*23+5)
  h2=hash(id*41+11)
  q=p+.28*slow(sfbm(p*.42,3))
  stripe=smooth(.28,.78,sin(q.x*1.65+.65*sin(q.y*.95)+1.05*slow(sfbm(q*.48,3))))
  luma=color.x*.2126+color.y*.7152+color.z*.0722
  root_c=color*.26
  mid_c=color*(.82+.38*h)
  tip_c=mix(stripes,color*.16,.25)
  band_lo=.22+.14*(h-.5)
  band_hi=.72+.12*(h2-.5)
  mid=smooth(band_lo-.10,band_lo+.07,u)
  tip=smooth(band_hi-.04,.94,u)
  agouti=mix(mix(root_c,mid_c,mid),tip_c,tip)
  dark=mix(stripes*2.4,stripes,smooth(.20,.82,u))
  guard_c=mix(agouti,dark,stripe*.90)
  under_c=mix(color*.45,color*.82,.30+.65*u)*(1-.58*stripe)*(.88+.24*h2)
  color=mix(under_c,guard_c,g)
  rough=mix(.38,.23,g)
  medulla=mix(.66,.38,g)*smooth(.02,.25,luma)*(1-.75*smooth(.80,1,u))

// Glossy medulla-free human hair (scalp, beard, moustache, brows).
mat hair color=rgb(.14,.09,.055)
  ior=1.55
  shift=2.6
  azimuth=.28
  u=clamp(uv.x,0,1)
  h=hash(id*37+5)
  color=color*(.75+.45*h)*(.82+.25*smooth(0,.5,u))
  rough=.22+.08*h
  medulla=0
