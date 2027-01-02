// Materials. p is the point on the object in cm, id a random number per
// object; bump and displace are heights in cm. Colours of real things are
// measured, given as linear rgb().

// Dull and plain, pale grey-brown unless it has a colour. What says nothing
// about its material is made of this.
mat matte color=#b9b2a6
  rough = .75

// ---- Wood. `grain` is p with x along the longest side of the object and y
// through its thinnest. Wide things are glued up from boards, as in life, each
// from somewhere in its own trunk, whose heart runs at a slight angle some way
// below the face. So the years come out as nested arches in the middle of one
// board and as close lines all over the next. What says wood is that nothing
// about these lines is regular: years are wide and narrow, strong and faint,
// neighbours sway together where the trunk was crooked, each frays by itself,
// and between them there is something to see at every size, down to the
// vessels: short dark dashes, crowded where a year begins (`rows`), on which
// the highlight breaks up. Next to that come soft shades that follow the years
// in groups, and boards that differ from each other.
// grow is the width of a year in cm, ring how strong its line is and late how
// much of it is dark; fibre is the strength of the fine streaks, streak that of
// the shades. There are fine vessels to a cm across the grain, long cm each; fill
// is the share of places that have one and pore how dark they are. wave is how
// crooked the trunk was, fray how much the lines do by themselves, vary how much
// boards differ, dull how grey the wood is between its warm streaks, ribbon the
// stripes of fibres that lean now this way, now that; knot is the chance of a
// knot on 70 cm of a board, and the grain flows around it, sap that of a pale
// edge, from under the bark.
// Colours are those of oiled wood under a satin varnish.

// Brown wood of no particular tree; `board 5 piece 40` glues it from staves so
// wide and long, `knot .5` gives it knots and `sap .5` pale edges. Without `piece`
// boards are as long as the thing, with `board 0` as wide; `gloss` is how dull it
// is, 0 to 1.
mat wood color=rgb(.31,.17,.08) gloss=.36 grow=.2 ring=.4 late=.35 rows=.4 pore=.5 long=.9 fine=14 fill=.3 fibre=.65 streak=.35 dull=0 ribbon=0 knot=.12 sap=0 vary=.2 board=10 piece=0 uneven=.5 seam=.012 wave=1 fray=.05
  stock = .65,3,18
  // Boards of unequal width: each joint a little off its place.
  broad = if(board>0,board,1000)
  b = grain.z/broad+.5
  lo = uneven*(hash((floor(b),id*97,11))-.5)
  hi = 1+uneven*(hash((floor(b)+1,id*97,11))-.5)
  over = if(fract(b)<lo,-1,if(fract(b)>hi,1,0))
  row = floor(b)+over+17
  along = if(piece>0,grain.x/max(piece,1)+9*hash((row,id*97,12)),.5)
  nth = 20*floor(along)
  h = hash((row,id*97,nth+1))
  j = hash((row,id*97,nth+2))
  c = hash((row,id*97,nth+3))
  l = hash((row,id*97,nth+4))-.5
  g = (grain.x,grain.y*if(h>.5,1,-1),(fract(b)-over-.5)*broad)
  kx = g.x/70+h*9
  kn = floor(kx)
  big = (.35+1.2*hash((kn,h*911,9))^3)*step(hash((kn,h*911,2)),knot)+.0001
  kz = g.z-(hash((kn,h*911,5))-.5)*.7*broad
  away = (((fract(kx)-.2-.6*hash((kn,h*911,7)))*(26+30*fract(kn*.37+h*19)))^2+kz^2)^.5
  near = exp(-.35*(away/(big+.05))^2)*step(.001,big)
  // The trunk was never quite straight, and everything in it follows its bends.
  // They are too gentle for the finer patterns to stretch much, so those are
  // spared from working out by how much (`slow`): that halves the cost of wood.
  bend = slow(sfbm((g.x*.017+h*91,g.z*.06+h*37,g.y*.06+id*53),3,.38)*wave*(.6+1.2*fract(j*5)))
  y = g.y+.5*bend
  z = g.z+g.x*(c-.5)*.05+1.8*bend-1.1*slow(kz*near)
  q = (g.x+h*91,y+h*37,z+id*53)
  frayed = sfbm((q.x*.27,q.y*1.9,q.z*1.9),2,.6)
  // The heart rises or sinks a little along the board: a trunk grows thinner by
  // one or two hundredths, which draws the arches out to a hand and more.
  under = 2.5+6*h
  aside = (.2+1.3*abs(2*j-1)^1.2)*clamp(broad,8,14)*if(j>.5,1,-1)
  r = len(under+y+g.x*(.007+.023*fract(j*7))*if(fract(j*9)>.5,1,-1),z-aside)+slow(fray*frayed+1.2*big*near)
  strand = sfbm((q.x*.11,q.y*4,q.z*4),5,.65)
  shade = snoise((r*.22,h*50,g.x*.012))
  group = sfbm((r*.8,h*50,9+g.x*.022),4,.8)
  wide = grow*(.7+.6*c)
  years = r/wide+slow(1.3*snoise((r*.25/wide,h*50,3))+.6*fray*strand)
  f = fract(years)
  // Summer wood darkens towards winter; spring wood begins with its vessels, a
  // little before the year is out, so that nothing pale lies between the two.
  // Where the face lies along a year, above the heart, its line is cut so
  // broad that hardly anything is left of it.
  cut = endgrain^2
  begun = years+.18*rows
  early = fract(begun)
  slant = max(cut,smooth(.05,.45,abs(z-aside)/r))
  own = clamp(.2+1.4*hash((floor(begun),h*911,c))^1.3+1.6*strand+1.1*shade+.7*group,.05,1.5)*(.65+.6*fract(c*7))*(.35+.65*slant)
  dark = (.6*smooth(1-late,1,f)^2+.5*smooth(.80,.95,f))*(1-smooth(.86,1,f))*(1-.65*rows)*own
  young = rows*smooth(.65,.18,early)*smooth(0,.18,early)*own
  v = sfbm((q.x/long,q.y*fine,q.z*fine)+5,2,.7)
  edge = .62-.6*fill-.5*(young-.35*rows)
  pore = clamp(pore,0,1.6)
  pores = pore*smooth(edge,edge+.13,v)
  tone = streak*(1.1*shade+1.2*group)
  side = min(abs(fract(b)-lo),abs(fract(b)-hi))*broad
  joint = clamp((seam-if(piece>0,min(side,(.5-abs(fract(along)-.5))*piece),side))*60+1)*min(.35+4*seam,.85)
  // Sapwood passes over softly, with a brown line where it begins.
  outer = r-len(under,abs(aside)+broad*(.5-.4*fract(c*5)))+shade
  sappy = step(fract(c*9),sap)
  color = mix(color,pow(color,.6),.5*sappy*smooth(-1.5,2,outer))*(1-.22*sappy*exp(-5*outer^2)*(.6+2*frayed))
  k = ring*(1.6*dark-.25+young)+.5*tone+.3*fibre*strand
  one = 1.6*vary*l
  color = pow(color,1+.5*k-.5*one)*(1-.35*k+.9*one)*(max(.3,1+fibre*strand)+.10*ribbon*snoise((q.x*.03+2,q.y*.2,q.z*.9)))
  ashen = dull*smooth(-.5,.6,snoise((r*.4,h*70,g.x*.012+40))+.4*bend+.8*(fract(l*13)-.5))
  color = mix(color,(1.02,1.0,.84)*(.3*color.x+.6*color.y+.1*color.z),ashen)
  color = color*(1-.6*pores)*(1-.25*cut)*(1-joint)
  core = smooth(big*1.1,big*.75,away+.12*frayed*big)
  color = mix(color,color*(.55,.38,.28)*(.9+.5*frayed+.25*sin(away*17)),.9*core)*(1-.35*smooth(big*2.2,big,away)*step(.001,big))
  bare = color
  rough = gloss+.15*fibre*strand+.25*pores+.14*cut
  haze = .2
  bump = .0011*strand-.004*pore*smooth(.2,.5,v)-.008*joint

// Light brown with open vessels in rows: tables, floors, barrels; `oak board 5
// piece 40` is a block of staves.
mat oak : wood color=rgb(.40,.245,.118) grow=.27 ring=.5 late=.5 pore=.8 fill=.42 rows=1 streak=.25 dull=.08 knot=.1 vary=.26 board=12 fibre=.6 sap=.08
// Pale, with wider years and bolder lines than oak: handles, chairs.
mat ash : oak color=rgb(.47,.335,.20) grow=.4 ring=.55 streak=.4 dull=0 knot=.02 sap=.3 wave=1.4
// Brown and oiled: good furniture. It turns from grey to orange along one
// board and is full of vessels.
mat walnut : wood color=rgb(.205,.111,.055) gloss=.46 ring=.42 pore=.95 long=.8 fine=12 fill=.45 streak=.55 dull=.3 knot=.06 fibre=.9 sap=.12 fray=.04
  spec = .28
  haze = .03
// Yellow, with many fine lines and some knots: shelves, boxes.
mat pine : wood color=rgb(.56,.345,.155) grow=.19 ring=.28 late=.75 pore=.85 long=.45 fine=13 fill=.2 rows=0 streak=.6 knot=.3 vary=.12 board=12 fibre=.65 fray=.03
// Very pale and even: spoons, plywood.
mat birch : wood color=rgb(.57,.40,.235) grow=.26 ring=.14 late=.25 pore=.15 rows=0 streak=.3 knot=.03 vary=.12 fibre=.2 fray=.06
// Pale, hard and even: chopping boards, violins.
mat maple : wood color=rgb(.52,.355,.205) grow=.26 ring=.16 late=.25 pore=.12 rows=0 streak=.25 knot=.02 vary=.1 fibre=.16 fray=.05
// Reddish brown and fine: old furniture.
mat cherry : wood color=rgb(.27,.125,.055) grow=.24 ring=.25 late=.25 pore=.3 rows=.2 streak=.45 knot=.06 fibre=.3 fray=.06
// Dark red-brown, with bands that shimmer.
mat mahogany : wood color=rgb(.160,.068,.033) grow=.45 ring=.15 late=.3 pore=.8 long=1 fine=12 fill=.45 rows=0 streak=.4 knot=0 fibre=.45 ribbon=1
// Golden brown and streaked: decks, garden chairs.
mat teak : wood color=rgb(.25,.135,.062) grow=.3 ring=.45 late=.4 pore=.7 rows=.6 streak=.7 dull=.15 knot=.03 fibre=.5 sap=.08
// Nearly black and very smooth: piano keys, chess men.
mat ebony : wood color=rgb(.022,.018,.016) grow=.16 ring=.2 pore=.5 long=.5 streak=.35 vary=.15 dull=.3 knot=0 gloss=.26
  stock = 1.1,3.8,30
// Yellowish strips, glued side by side, each with the joints of the cane.
mat bamboo : wood color=rgb(.50,.30,.12) grow=.9 ring=.1 late=.3 pore=.5 long=2 fine=16 rows=0 streak=.25 knot=0 board=2 uneven=0 fibre=.45 wave=.1 fray=.02
  stock = .7,4,30
  node = abs(fract(g.x/26+h*9)-.5)*26
  color = color*(1-.3*exp(-(node*node)*30)+.12*exp(-(node-.5)*(node-.5)*9))

// Paint over wood: brushed on, chipped where edges get knocked.
mat painted color=#8fa39a gloss=.42 : wood color=rgb(.38,.26,.15) gloss=.7 seam=.05
  brushed = sfbm((grain.x*.25,grain.y*9,grain.z*9),3)
  chip = smooth(.75,.95,.35*smooth(.8,3,curve)+.55*sfbm(p*1.3+id*9,5)+.45)
  color = mix(color*(1+.05*brushed+.08*sfbm(p*.2,3))*(1-.8*joint),bare,chip)
  rough = mix(gloss+.08*brushed,.75,chip)
  haze = 0
  bump = .0016*brushed-.002*pores-.01*chip-.5*seam*joint

// Out in the weather: bleached to grey where the wood is soft, the hard lines
// of late summer standing out, with cracks along the grain where it has dried,
// and the marks of what stood and dripped there.
mat planks : wood color=rgb(.29,.205,.13) gloss=.62 ring=.5 pore=.4 fibre=.55 streak=.5 knot=.35 vary=.3 seam=.22
  grey = smooth(-.3,.45,sfbm((q.x*.05,q.y*.6,q.z*.6)+7,3)-.3*dark)
  split = smooth(.972,.993,ridge((q.x*.016,q.y*.55,q.z*.55)+3,2))*smooth(0,.3,snoise((q.x*.03,q.y*.3,q.z*.3)+21))
  spill = smooth(.12,.5,sfbm(p*.11+id*31,4))
  color = mix(color,rgb(.30,.28,.25)*(1+.5*strand)*(1-.35*dark),.65*grey)*(1-.8*split)*(1-.22*spill)
  haze = 0
  bump = bump*2.5+.006*dark-.06*split-.02*core

// Years of sun and rain: silver, the soft wood washed out between the rings.
mat driftwood : wood color=rgb(.29,.255,.215) gloss=.86 pore=.3 fibre=.5 streak=.5 knot=.9 seam=.35
  split = smooth(.955,.99,ridge((q.x*.03,q.y*1.1,q.z*1.1)+3,3))
  color = color*(1-.45*split)
  haze = 0
  bump = bump*3+.03*dark-.09*split

// Thin layers of birch, that show as stripes where it is cut.
mat plywood : birch
  ply = step(.5,fract(p.y*3))
  color = mix(color,color*(.66+.4*ply)*(1+.5*strand),1-abs(n.y))

// Pressed cork, brown and full of pores.
mat cork color=rgb(.40,.235,.12)
  stock = .2,.5,2
  c = p*3.2+.35*sfbm(p*4,2)
  k = crack(c)
  color = color*(.62+.6*cellid(c))*(1+.25*sfbm(p*7,3))*(1-.6*smooth(.16,0,k))
  rough = .88
  bump = .03*smooth(0,.3,k)+.02*sfbm(p*6,4)-.05*smooth(.1,.6,spots(p*1.7,3))

// ---- Stone and earth. o keeps two stones of one kind from being the same.

// Plain rough stone, grey-brown.
mat stone color=rgb(.30,.27,.225)
  stock = 2.6,3.8,25
  o = id*50
  lay = sfbm(p*(.25,.5,.25)+o,4)
  grit = sfbm(p*7+o,4)
  color = color*(1+.28*lay+.22*grit)*(1-.35*smooth(.1,.7,spots(p*5,3)))
  rough = .82+.1*grit
  bump = .10*sfbm(p*.5+o,3)+.045*ridge(p*1.4+o,5)+.012*grit

// Cracks that other minerals once filled: they run one way through the stone and
// never close, crisp on one side and seeping into the stone on the other. A
// second set lies on the first for a while and then parts from it: these are
// the forks. What lies between is calm.
mat marble color=rgb(.80,.77,.725) vein=rgb(.20,.19,.19) gloss=.13
  stock = 2.7,4.6,60
  q = p+id*97
  bend = 9*snoise(q*.021+3)+2.2*snoise(q*.075)+.42*sfbm(q*.33+7,4,.55)
  main = (.74*q.x-.62*q.z+.5*q.y+bend)/9
  part = .5*clamp(1.6*snoise(q*.05+11)-.05)
  s1 = (fract(main)-.35-.3*hash((floor(main),3)))*9
  s2 = (fract(main+part)-.35-.3*hash((floor(main+part),3)))*9
  much = smooth(-.5,.55,sfbm(q*.06+floor(main)*9,2))*(.3+.7*hash((floor(main),8)))
  wide = .05+.2*much^2
  wisp = .6+.8*sfbm((s1*1.4,main*3+bend,(.62*q.x+.74*q.z)*.12),3)
  seep = step(s1,0)*(.6*smooth(-1.2,0,s1)^2+.3*smooth(-4.5,0,s1))*(.2+.8*much)*wisp
  fork = clamp(part*7)*(.3+.7*much)*(.75*smooth(wide*.6,0,abs(s2))+.2*step(s2,0)*smooth(-.9,0,s2)^2)
  hair = (.55*q.x+.83*q.z-.3*q.y+4*snoise(q*.06+5)+.5*sfbm(q*.4+2,3))/5
  flaw = .3*smooth(.03,0,abs(fract(hair)-.5)*5)*smooth(0,.4,snoise(q*.09+8))
  k = clamp(max(smooth(wide,0,abs(s1))*(.4+.6*much),max(seep,max(fork,flaw))))
  cloud = sfbm(q*.045,2)
  color = mix(color*(1+.035*cloud),vein*(1+.3*cloud),.62*k)
  rough = gloss+.02*cloud+.05*k
  haze = .12

// Beige stone in layers, with holes in them: floors, walls.
mat travertine : marble color=rgb(.62,.50,.36) vein=rgb(.36,.25,.155) gloss=.4
  band = sfbm(p*(.05,.9,.05)+id*50,5)
  hole = spots(p*(.7,2.4,.7),3)*smooth(0,.35,band)
  color = color*(1+.3*band)*(1-.7*smooth(.05,.6,hole))
  rough = gloss+.4*smooth(.05,.3,hole)
  bump = -.18*hole+.004*band

// Crystals of feldspar, quartz and mica, cut and polished.
mat granite color=rgb(.36,.33,.30) gloss=.14
  stock = 2.7,4.8,60
  g = p*2.6+.25*sfbm(p*5,2)+id*50
  a = cellid(g)
  c = cellid(g*2.3+9)
  white = step(.42,a)*(1+.5*(a-.6))
  mica = step(.80,c)
  color = color*(.55+1.05*white)*(1+.18*sfbm(g*2,3))*(1-.9*mica)
  rough = gloss+.05*white+.12*mica
  haze = .1
  bump = .0008*sfbm(p*20,2)

// Split along its layers: broad plates with long low edges, silky between.
mat slate color=rgb(.062,.068,.077)
  stock = 2.8,4.8,60
  o = id*50
  lay = sfbm(p*(.16,2.2,.16)+o,4)
  rift = 4*sfbm(p*(.07,.5,.07)+o,2)+.12*sfbm(p*(.9,1.5,.9)+o,3)
  plate = floor(rift)+smooth(0,.12,fract(rift))
  silk = sfbm(p*(2.2,5,.9)+o,4)
  color = color*(1+.35*lay+.3*silk)+rgb(.035,.020,.009)*smooth(.0,.9,sfbm(p*.12+9,6,.6))
  rough = .52+.10*silk+.05*lay
  bump = .026*plate+.05*sfbm(p*(.3,.6,.3)+o,3)+.006*silk+.003*sfbm(p*9,3)

// Dark fine-grained volcanic stone, broken along rough joints.
mat basalt color=rgb(.090,.094,.102)
  stock = 2.9,5.2,65
  o = id*50
  w = (p.x*.86+p.z*.51,(p.y*.92+p.x*.28-p.z*.25)*1.5,p.z*.86-p.x*.51)+o
  facet = .6*ridge(w*.08,4)+.4*ridge(w*.24+5,3)
  pit = smooth(.38,.86,spots(p*2.2+o,3,.7))
  grain = .45*sfbm(p*2.8+o,4)+.30*sfbm(p*11+o,3)
  color = color*(1+.28*grain)*(.78+.42*facet)*(1-.25*pit)
  rough = clamp(.76+.16*sfbm(p*1.5+o,3)-.12*facet+.10*pit,.58,.94)
  bump = .18*(facet-.5)+.06*grain-.09*pit

// Yellow-brown and grainy, in soft layers.
mat sandstone color=rgb(.45,.33,.205)
  stock = 2.2,3,15
  band = sfbm((p.y*1.1+.5*sfbm(p*.12,3),id*50,p.z*.02),5)
  grain = sfbm(p*26,3)
  color = color*(1+.32*band+.22*grain)
  rough = .92
  bump = .03*band+.008*grain+.05*sfbm(p*.7,4)-.03*smooth(.1,.6,spots(p*2,3))

// Pale stone with hardly a pattern: old houses.
mat limestone : sandstone color=rgb(.56,.50,.40)

// Grey, with clouds, small holes and fine cracks.
mat concrete color=rgb(.33,.30,.26)
  stock = 2.3,3.5,18
  o = id*50
  cloud = sfbm(p*.09+o,5)
  pit = spots(p*.9+o,3,.7)*smooth(-.25,.5,sfbm(p*.3+o,3))
  crazed = smooth(.05,.0,crack(p*.12+.12*sfbm(p*.5,4)+o))*smooth(.1,.5,sfbm(p*.05,3))
  color = color*(1+.28*cloud+.13*sfbm(p*5,4))*(1-.5*smooth(.12,.7,pit))*(1-.5*crazed)
  rough = .78-.12*cloud
  bump = .012*sfbm(p*2.5,4)-.30*pit+.03*sfbm(p*.35,3)-.03*crazed

// Off-white, smoothed by hand: walls.
mat plaster color=rgb(.76,.72,.63)
  stock = 1.2,2,8
  sweep = sfbm(p*(.22,.35,.22)+id*50,4)
  color = color*(1+.07*sweep+.05*sfbm(p*3,4))
  rough = .84
  bump = .05*sweep+.01*sfbm(p*2.2,4)-.03*smooth(.1,.5,spots(p*.8,4))

// White and powdery.
mat chalk : plaster color=rgb(.79,.77,.72)
  bump = bump+.012*sfbm(p*8,3)

// Courses run along the longer side of a face; one brick is 21 by 6.5 cm.
mat brick color=rgb(.31,.115,.075) mortar=rgb(.30,.27,.225)
  stock = 1.9,3,15
  c = uv/(22,7.5)+(0,.5)
  row = floor(c.y)
  x = c.x+.5*fract(row*.5)*2
  at = (fract(x)*22,fract(c.y)*7.5)
  edge = min(min(at.x,22-at.x),min(at.y,7.5-at.y))+.28*sfbm(p*1.4,4)
  body = smooth(.42,.62,edge)
  one = hash((floor(x),row,id*97))
  two = hash((floor(x)+31,row,id*97))
  grit = sfbm(p*8,4)
  burnt = smooth(.0,.7,sfbm(p*.35+one*40,4)+.5*two-.3)
  color = color*(.72+.6*one)*(1+.3*grit)*(1-.5*burnt*(.7,1,1))
  color = mix(mortar*(1+.25*grit+.15*sfbm(p*.4,3)),color,body)
  rough = .9
  bump = .55*body+.03*grit+.05*sfbm(p*1.7,3)-.10*body*smooth(.05,.5,spots(p*1.3,4))

// Red-brown fired clay without a glaze: flowerpots, tiles.
mat terracotta color=rgb(.50,.215,.115)
  stock = 1.9,3.2,40
  fire = sfbm(p*.16+id*50,4)
  color = color*(1+.22*fire*(1,1.25,1.4)+.12*sfbm(p*4,4))+rgb(.07,.06,.05)*smooth(-.1,.9,sfbm(p*.1+7,6,.6))
  rough = .84+.08*fire
  bump = .012*sfbm(p*(.5,3,.5),4)+.004*sfbm(p*14,3)-.015*smooth(.1,.5,spots(p*2.4,3))

// Dark brown clay, not fired.
mat clay : terracotta color=rgb(.27,.17,.115)

// Marble chips set in cement, ground flat and polished.
mat terrazzo color=rgb(.62,.58,.51) gloss=.2
  stock = 2.4,4.4,40
  c = p*.8+.18*sfbm(p*2.4,3)+id*50
  d = p*2.1+.15*sfbm(p*5,2)+7
  a = smooth(.10,.13,crack(c))*step(.35,cellid(c))
  b = smooth(.12,.17,crack(d))*step(.55,cellid(d))
  kind = cellid(c+100)
  chips = mix(mix(rgb(.74,.70,.62),rgb(.40,.115,.07),step(.45,kind)),rgb(.075,.10,.095),step(.72,kind))
  chips = chips*(1+.25*sfbm(p*3,4))
  fines = mix(rgb(.70,.62,.50),rgb(.17,.14,.12),step(.78,cellid(d+50)))
  color = mix(color*(1+.08*sfbm(p*4,3)),fines,b)
  color = mix(color,chips,a)
  rough = gloss+.1*(1-a)*(1-b)
  haze = .1
  bump = .001*(a+b)

// The black top of a road, with pale stones where it is worn.
mat asphalt color=rgb(.05,.047,.043)
  stock = 2.3,1.5,3
  c = p*1.5+.2*sfbm(p*3,3)
  k = crack(c)
  one = cellid(c)
  worn = clamp(.45+sfbm(p*.08+id*50,4))
  top = smooth(.04,.30,k)*smooth(.25,.6,one)
  color = color*(1+.5*sfbm(p*9,3))+rgb(.10,.092,.08)*top*worn*(.3+1.4*one)
  rough = .84-.12*top
  bump = .13*top+.05*smooth(.05,.35,crack(p*4))+.012*sfbm(p*10,3)

// Small stones lying close, of many greys.
mat gravel color=rgb(.27,.245,.21)
  stock = 2.6,2,6
  c = p*.62+.12*sfbm(p*1.3,2)
  k = crack(c)
  one = cellid(c)
  color = color*(.45+1.15*one)*(1+.3*sfbm(p*3+one*40,4))*smooth(-.05,.22,k)
  rough = .82
  displace = .55*smooth(0,.55,k)*(.6+.6*one)
  bump = .02*sfbm(p*5,4)

// Paving of round stones, wide as a hand.
mat cobble : gravel color=rgb(.20,.185,.165) coarse=4.5
  rough = .7
  bump = .05*sfbm(p*1.6,5)

// Dry yellow sand, smooth: add `rippled` or `dunes`.
mat sand color=rgb(.47,.345,.205)
  stock = 1.6,.3,1
  grain = cells(p*22)
  grit = cellid(p*4.8+.3*sfbm(p*2.5,2))
  speck = .82+.36*grit+.24*step(.90,cellid(p*8.5+4))-.20*step(.90,cellid(p*7.3+9))
  color = color*(.76+.52*cellid(p*22))*speck*(1+.16*sfbm(p*.06,4)+.13*sfbm(p*.45,4)+.11*sfbm(p*2.0,3))
  rough = clamp(.66+.20*sfbm(p*2.4,3)-.14*step(.87,grit),.46,.90)
  bump = .28*sfbm(p*.22,4)+.14*sfbm(p*1.1,4)+.075*sfbm(p*4.2,3)+.035*grit-.035*grain

// Loose crystals: dull in the mass, with facets that flash.
mat snow color=rgb(.86,.88,.90)
  stock = .3,.3,1
  c = p*13
  i = floor(c)
  tilt = dot((hash(i),hash(i+31),hash(i+67))-.5,fract(c)-.5)
  rough = .34
  sheen = .3
  bump = .06*tilt+.12*sfbm(p*.35,5)+.02*sfbm(p*6,3)

// ---- Glazed and fired. A glaze runs: thin and brown over edges, pooled
// between them, with iron specks burnt through from the clay.

// Pottery thrown by hand, with a glaze that is beige unless it has a colour.
// `speck` is how many brown specks it has.
mat stoneware color=rgb(.62,.555,.44) speck=1 gloss=.13 hand=1
  stock = 2.3,4.6,150
  thrown = sfbm((p.y*1.2,id*50,len(p.x,p.z)*.25),3)
  pool = sfbm(p*.5+id*50,4)
  bare = smooth(1,5,curve+2*pool)*speck
  iron = smooth(.08,.4,spots(p*4.2+id*50,4,.9))*smooth(-.3,.4,sfbm(p*.5,3))*speck
  color = color*(1+hand*(.12*pool+.05*thrown))*(1-(.45,.62,.75)*.8*bare)*(1-(.6,.75,.85)*iron)
  rough = .45
  coat = 1-.5*bare
  coatrough = gloss+.07*sfbm(p*.6+9,4)+.2*bare
  haze = .15
  bump = hand*(.018*thrown+.012*pool-.004*smooth(.1,.6,spots(p*7,2)))

// Cast in a mould: hardly a trace of a hand.
mat porcelain : stoneware color=rgb(.75,.75,.725) speck=0 gloss=.05 hand=.15
  stock = 2.4,5.2,260

// Red-brown pottery under a clear glaze.
mat earthenware : terracotta color=rgb(.40,.15,.07)
  coat = .9
  coatrough = .1+.1*sfbm(p*.6,4)
  haze = .15

// Grey-green glaze with fine cracks.
mat celadon : stoneware color=rgb(.335,.44,.35) speck=0 gloss=.07
  craze = smooth(.018,.0,crack(p*1.1+.1*sfbm(p*2,3)))
  color = color*(1-(.32,.16,.22)*smooth(.6,-2,curve+1.2*pool))*(1-.22*craze)

// White glaze shocked in cold ash: carbon blackens every crack.
mat raku : stoneware color=rgb(.60,.56,.48) speck=0 gloss=.16
  w = p+.18*sfbm(p*2,3)
  big = smooth(.05,.018,crack(w*.55+id*50))
  fine = smooth(.05,.015,crack(w*1.5+id*50))
  smoke = smooth(.05,.6,sfbm(p*.3+id*20,5))
  color = color*(1-.75*smoke)*(1-.93*big)*(1-.7*fine*smooth(-.1,.4,sfbm(p*.4+3,3)))
  bump = bump-.006*big

// White and glossy over iron, chipped to black at the edges: pots, signs.
mat enamel : porcelain color=rgb(.78,.79,.76)
  chip = smooth(.62,.7,.32*smooth(1,5,curve)+.75*sfbm(p*.9+id*50,5)+.02)
  color = mix(color,rgb(.03,.03,.035),chip)
  coat = 1-chip
  bump = bump-.05*chip

// Glazed tiles, `square` cm wide, with `grout` in between: kitchens, bathrooms.
mat tile color=rgb(.72,.75,.73) square=10 grout=rgb(.33,.31,.28) gloss=.07
  stock = 2.2,4.5,50
  c = uv/square
  one = hash((floor(c.x),floor(c.y),id*97))
  two = hash((floor(c.x),floor(c.y)+57,id*97))
  g = (fract(c.x)-.5,fract(c.y)-.5)
  edge = (.5-max(abs(g.x),abs(g.y)))*square+.02*sfbm(p*3,3)
  k = smooth(.08,.15,edge)
  color = mix(grout*(1+.3*sfbm(p*3,4)),color*(.93+.14*one)*(1+.05*sfbm(p*.4,3)),k)
  rough = mix(.9,.35,k)
  coat = k
  coatrough = gloss+.05*sfbm(p*.5+9,3)
  bump = k*(.10+.03*smooth(.1,1.2,edge)+square*.008*(g.x*(one-.5)+g.y*(two-.5))+.006*sfbm(p*.5,2))

// ---- Metal. Colour is the reflectance seen straight on, rim how it departs
// from the textbook curve near the edge, both from measured n and k. Polish
// always leaves a wide faint skirt around the highlight. Tarnish takes dim out
// of the colour, less where hands and cloths rub the edges. It hardly changes
// the gloss: in the sun a spot half again as rough shines five times as bright.

// Any metal: `color` is what it is tinted, `gloss` 0 a mirror and .5 dull,
// `tarnish` 1 long not cleaned.
mat metal color=rgb(.669,.639,.598) rim=rgb(.79,.82,.87) gloss=.19 skirt=.3 tarnish=0 dim=.5
  stock = 7.8,5.1,600
  hand = sfbm(p*.5+id*50,4)
  dull = tarnish*clamp(.55+.45*sfbm(p*.22+id*20,6)-.10*curve)
  color = color*(1-dim*dull)
  metal = 1
  rimtint = rim
  rough = gloss+.05*hand+.03*sfbm(p*4,3)+.05*dull
  haze = skirt
  bump = .004*sfbm(p*.35+id*30,3)

// Grey, neither dull nor a mirror; `brushed` and `polished` are other finishes.
mat steel : metal
// A bluish mirror: taps, old cars.
mat chrome : metal color=rgb(.62,.63,.635) rim=rgb(.73,.76,.82) gloss=.035 skirt=.07
  rough = gloss+.012*(1+hand)
// Nearly white, tarnished here and there; `tarnish 0` is freshly cleaned.
mat silver : metal color=rgb(.962,.949,.919) rim=rgb(.98,.99,1) gloss=.12 tarnish=.7 dim=(.12,.2,.32)
  stock = 10.5,2.7,500
// Yellow; it never tarnishes.
mat gold : metal color=rgb(1,.77,.34) rim=rgb(.97,1,.98) gloss=.13
  stock = 19.3,2,300
// Yellow, brown where nobody rubs it; `tarnish 0` is freshly cleaned.
mat brass : metal color=rgb(.89,.72,.37) rim=rgb(.95,.98,1) gloss=.17 skirt=.45 tarnish=1 dim=(.30,.38,.42)
  stock = 8.5,3.5,700
// Reddish, brown where nobody rubs it; `patina` turns it green.
mat copper : metal color=rgb(.91,.55,.41) rim=rgb(.98,.95,.95) gloss=.17 skirt=.4 tarnish=1 dim=(.28,.50,.58)
  stock = 8.9,3.7,300
// Dark brown metal with bright edges: statues, bells.
mat bronze : metal color=rgb(.74,.50,.31) rim=rgb(.97,.99,.98) gloss=.28 skirt=.4 tarnish=1.2 dim=(.55,.64,.70)
  stock = 8.8,3.5,900
// Black with scale from the forge.
mat iron : metal color=rgb(.44,.425,.41) rim=rgb(.77,.77,.80) gloss=.38 skirt=.2 tarnish=1.2 dim=.55
  stock = 7.5,4.8,150
  bump = .02*sfbm(p*.8,5)
// Pale grey with a soft shine: tins, laptops.
mat aluminium : metal color=rgb(.912,.914,.92) rim=rgb(.89,.92,.95) gloss=.3 skirt=.35
  stock = 2.7,5.1,500
// The same as `aluminium`.
mat aluminum : aluminium
// Like silver with a touch of yellow: fittings, coins.
mat nickel : metal color=rgb(.70,.64,.56) rim=rgb(.81,.83,.87) gloss=.16 skirt=.1
// Dull and grey: old mugs and plates.
mat pewter : metal color=rgb(.55,.54,.52) rim=rgb(.8,.82,.85) gloss=.36
  stock = 7.3,2.6,120
// Pale grey with a dull shine: cans, toys.
mat tin : metal color=rgb(.72,.70,.66) rim=rgb(.8,.82,.85) gloss=.3
  stock = 7.3,2.7,90
// Dull grey-brown; `heated` turns it blue and gold.
mat titanium : metal color=rgb(.58,.555,.52) rim=rgb(.78,.81,.85) gloss=.32
  stock = 4.5,5,800
// Dark, dull and soft.
mat lead : metal color=rgb(.40,.40,.42) rim=rgb(.77,.78,.81) gloss=.5
  stock = 11.3,1.2,8
// Grey crystals as large as fingernails: buckets, roofs.
mat zinc : metal color=rgb(.76,.775,.79) rim=rgb(.8,.85,.9) gloss=.3
  one = cellid(p*.8+.16*sfbm(p*2.5,3)+id*50)
  color = color*(.70+.4*one)
  rough = rough+.2*(one-.4)
// A looking glass.
mat mirror : metal color=rgb(.90,.915,.90) rim=1 gloss=0 skirt=0
  rough = 0
  bump = .0008*sfbm(p*.05,2)
// Pressed flat, crumpled, smoothed out again.
mat foil : aluminium gloss=.12
  w = p*.5+.25*sfbm(p*.6,3)+id*50
  bump = .30*crack(w)+.12*crack(w*2.3)+.03*crack(w*6)

// Black and rough: pans, stoves.
mat castiron color=rgb(.030,.028,.027)
  stock = 7.2,4.5,80
  seasoned = sfbm(p*.4+id*50,5)
  color = color*(1+.25*seasoned)
  rough = .46+.07*seasoned
  haze = .3
  bump = .035*sfbm(p*3.2,4)-.02*smooth(.1,.6,spots(p*3,3))

// Iron that has rusted all over. `rusty` rusts another metal in patches.
mat rust color=rgb(.175,.058,.018)
  stock = 7,4,60
  m = sfbm(p*.24+id*50,8,.64)
  flake = floor(m*5)+smooth(0,.3,fract(m*5))
  color = mix(color*(1+.4*sfbm(p*5,4)),rgb(.30,.112,.035),smooth(-.6,.9,m))*(1-.35*smooth(.2,-1,m))
  rough = .93
  bump = .022*flake+.018*sfbm(p*5,5)

// ---- Clear things. tint is what is left of white light after depth cm,
// absorb what is lost per cm; for drinks it is fitted to the light through a
// glass of 6 cm, since three numbers cannot follow a spectrum at all depths.
// abbe says how little a thing parts colours: 56 for water and most others.
// No glass is quite flat.

// Clear, faintly green where it is thick. For vessels and solid things; a pane
// is `window`.
mat glass
  stock = 2.5,5.3,450
  color = #fff
  clear = 1
  rough = 0
  ior = 1.52
  abbe = 62
  tint = rgb(.93,.97,.95)
  depth = 8
  rank = 2
  bump = .0012*sfbm(p*.45+id*50,2)

// Green glass, as wine is sold in.
mat bottle : glass
  tint = rgb(.17,.29,.04)
  depth = .5
  bump = .005*sfbm(p*.5+id*50,3)
// Brown glass, as beer is sold in.
mat amber : bottle
  tint = rgb(.75,.28,.02)
// Deep blue glass.
mat cobalt : bottle
  tint = rgb(.02,.07,.62)
// Clearer than glass, and more brilliant: wine glasses, prisms.
mat crystal : glass
  stock = 3.1,4,900
  ior = 1.56
  abbe = 47
  tint = rgb(.985,.985,.985)
  bump = .0005*sfbm(p*.3+id*50,2)
// A thin pane of glass.
mat window : glass
  color = rgb(.975,.99,.98)
  thin = 1
  bump = .012*sfbm(p*.11+id*50,2)
// Clear ice, a little uneven.
mat ice : glass
  stock = .92,3.6,30
  ior = 1.31
  tint = rgb(.93,.98,1)
  depth = 40
  bump = .05*sfbm(p*.5+id*50,3)
// A soap film drains: thin and pale at the top, bands of colour below.
mat bubble : glass
  thin = 1
  tint = #fff
  film = 330-p.y*26+190*sfbm(p*(.22,.5,.22)+(0,t*.12,id*50),4)

// Clear water, to fill a glass or to lie as drops. It swallows red: hardly any
// in a glass, half of it on the way to the floor of a pool and back.
mat water
  stock = 1,1.5,1
  color = #fff
  clear = 1
  rough = 0
  ior = 1.333
  tint = rgb(.862,.966,.994)
  depth = 60
  visc = .001

// Water that sparkles: `fizz` says how much. For a while bubbles stay afloat.
mat soda : water
  fizz = 1
  foam = .9

// Bubbles in a liquid: nothing, with priority.
mat air : water
  tint = #fff
  ior = 1
  rank = 9

// Black coffee with small bubbles.
mat coffee : water
  absorb = rgb(2.6,5.4,12)
  foam = 3
// Black tea: clear, red-brown.
mat tea : water
  absorb = rgb(.105,.32,1.4)
// Red wine.
mat wine : water
  ior = 1.342
  absorb = rgb(.6,3.8,4.4)
  foam = 1.2
// White wine: pale yellow.
mat whitewine : wine
  absorb = rgb(.055,.08,.24)
// Rosé wine: pale red.
mat rose : wine
  absorb = rgb(.05,.34,.27)
// Golden beer that sparkles.
mat beer : soda
  ior = 1.345
  absorb = rgb(.06,.165,.55)
// Clear and golden brown.
mat whisky : water
  ior = 1.357
  absorb = rgb(.08,.34,1.3)
// Dark brown, and sparkles.
mat cola : soda
  ior = 1.349
  absorb = rgb(1.3,2.9,5.6)
// Clear and golden, so thick that it runs slowly.
mat honey : water
  ior = 1.494
  absorb = rgb(.09,.34,1.6)
  visc = 5
// Maple syrup, the thick kind for pancakes: it folds where it lands and runs in
// fingers.
mat syrup : water
  ior = 1.458
  absorb = rgb(.22,.95,4.4)
  visc = 2
// Cooking oil: clear and yellow.
mat oil : water
  ior = 1.469
  absorb = rgb(.05,.05,.62)
  visc = .07
// Nearly black, with a touch of blue.
mat ink : water
  absorb = rgb(95,85,45)

// Cloudy ones: light goes in, wanders and comes out nearby.
mat milk color=rgb(.88,.86,.76)
  stock = 1,1.5,1
  rough = .06
  ior = 1.348
  sss = .8
  radius = .11
  visc = .002
  foam = 3
  clean = 1
// Two liquids stirred together; uv.x is the share of the second. What one
// absorbs and the other scatters makes the colour (Kubelka and Munk).
mat stirred absorbs=rgb(4.6,8,12) scatters=.1 absorbs2=rgb(.2,.28,.8) scatters2=25 : milk
  k = 2.7*mix(absorbs,absorbs2,uv.x)/mix(scatters,scatters2,uv.x)
  color = 1+k-sqrt(k*k+2*k)
// Films of a liquid around bubbles too fine to look through, with walls all over
// that scatter light, some 24 of them per cm.
mat froth absorbs=rgb(4.6,8,12) : milk
  k = 2.7*absorbs/24
  color = 1+k-sqrt(k*k+2*k)
// What crumb looks like through where it has drunk: a filter close over it, as
// full as uv.x says.
mat soaked stain=rgb(.65,.49,.13)
  thin = 1
  clear = 1
  ior = 1
  rough = 0
  color = mix((1,1,1),stain,smooth(.04,.5,uv.x+.3*smooth(0,.12,uv.x)*sfbm(p*4.5,4)))
// Orange juice.
mat juice : milk color=rgb(.84,.40,.035)
  radius = (.3,.15,.03)
// Thicker than milk, and a touch more yellow.
mat cream : milk color=rgb(.90,.84,.66)
  visc = .04
// Melted chocolate, dark and glossy. The firm one is `cocoa`.
mat chocolate color=rgb(.095,.034,.015) : milk
  ior = 1.46
  rough = .09
  sss = .25
  radius = (.03,.014,.008)
  visc = 3
// Golden brown sauce, thick and glossy.
mat caramel : milk color=rgb(.50,.20,.035)
  ior = 1.49
  rough = .07
  radius = (.35,.14,.04)
  visc = 4
// What paint and batter are as long as they flow: pour and with look for the
// wet one of a name first.
mat wet_paint color=rgb(.38,.46,.48) : milk
  stock = 1.2,1.5,1
  ior = 1.48
  rough = .05
  sss = .3
  radius = (.02,.012,.008)
  visc = 1.5
// What pancakes are baked from.
mat wet_batter : milk color=rgb(.80,.66,.40)
  rough = .14
  sss = .5
  radius = (.1,.07,.04)
  visc = 2

// ---- Cloth: threads that cross over and under, count to the cm, each its
// own shade. twill steps the crossings sideways, as in denim; weft tints the
// threads across.

// Any woven cloth. `count` is how many threads it has to the cm, `slub` how
// uneven they are, `fuzz` how hairy it is; `twill 1` weaves it as jeans are.
mat cloth color=rgb(.42,.37,.28) weft=1 count=13 twill=0 slub=.35 fuzz=.3 fabric=(160,.08)
  stock = .4,.1,1
  q = uv*count
  i = floor(q)
  f = fract(q)-.5
  plain = abs(step(.5,fract(i.x/2))-step(.5,fract(i.y/2)))
  over = if(twill,step(.25,fract((i.x+i.y+.5)/4)),plain)
  h = mix((1-3.4*f.y^2)*(1-1.7*f.x^2),(1-3.4*f.x^2)*(1-1.7*f.y^2),over)
  one = mix(hash((i.y,id*97,2)),hash((i.x,id*97,1)),over)-.5
  yarn = mix(sfbm((q.x*.12,q.y*1.1,id*50),4),sfbm((q.x*1.1,q.y*.12,id*50+9),4),over)
  color = color*mix(weft,1,over)*(.34+.86*h)*(1+slub*(one+yarn))*(1+.06*sfbm(p*.25+id*50,4))
  rough = .84
  spec = .4
  sheen = fuzz
  bump = (.26*h+.14*slub*yarn)/count+.02*sfbm(p*.4+id*50,3)

// Natural cloth with uneven threads: tablecloths, napkins.
mat linen : cloth color=rgb(.55,.48,.36) count=12 slub=.7 fabric=(190,.12)
// Fine, plain cloth: shirts, sheets.
mat cotton : cloth color=rgb(.72,.70,.64) count=26 slub=.2 fabric=(130,.05)
// Heavy and stiff: bags, sails.
mat canvas : cloth color=rgb(.52,.44,.31) count=9 slub=.35 fabric=(340,.6)
// Coarse brown sacking.
mat burlap : cloth color=rgb(.32,.22,.115) count=4.2 slub=.9 fuzz=.5 fabric=(300,.45)
// What jeans are made of, pale where it rubs.
mat denim : cloth color=rgb(.050,.075,.135) weft=(7,4.8,2.8) count=21 twill=1 slub=.9 fabric=(400,.35)
  color = color*(1+(.28,.25,.2)*sfbm(p*.12+id*50,5)+(.8,.7,.5)*smooth(1,6,curve))
// Rough brown wool with flecks of colour: jackets.
mat tweed : cloth color=rgb(.17,.135,.09) weft=(1.9,1.8,1.7) count=6 twill=1 slub=.8 fuzz=.8 fabric=(330,.2)
  color = color+rgb(.20,.09,.03)*smooth(.2,.6,spots(p*2.6+id*50,2))
// Thick and hairy: blankets, coats.
mat wool : cloth color=rgb(.40,.35,.28) count=7 slub=.4 fuzz=.9 fabric=(260,.12)
  hair = ridge(p*6+1.2*sfbm(p*3,2),3)
  color = color*(.75+.35*hair)
  bump = bump*.6+.03*hair
// Thin and shining; it falls in soft folds.
mat silk : cloth color=rgb(.55,.49,.40) count=55 slub=.3 fuzz=.1 fabric=(60,.015)
  rough = .34
  spec = 1
  aniso = .5
  bump = bump+.03*sfbm(p*.25,3)
// Knitted wool, stitch by stitch: jumpers, scarves.
mat knit color=rgb(.44,.39,.31) count=2.6 fabric=(300,.05)
  stock = .3,.1,1
  q = uv*count*(1,1.45)
  x = fract(q.x*2)-.5
  y = fract(q.y+1.1*abs(fract(q.x)-.5))-.5
  h = (1-3.5*y^2)*(1-2.75*x^2)
  wisp = sfbm((x*3,q.y*9,floor(q.x*2)),4)
  color = color*(.32+1.0*h)*(1+.28*wisp)*(1+.08*sfbm(p*.2+id*50,3))
  rough = .9
  spec = .3
  sheen = .9
  bump = (.42*h+.05*wisp)/count
// Dark into the pile, bright along it.
mat velvet color=rgb(.045,.0045,.008) fabric=(320,.12)
  stock = .4,.1,1
  nap = sfbm(p*(.2,.5,.2)+id*50,6)
  pile = sfbm(p*34,3,.8)
  color = color*(1+.2*nap)*(1+.9*pile)
  rough = .95
  spec = 0
  sheen = clamp(.55+.22*nap)*(1+.9*pile)
  bump = .06*sfbm(p*.35+id*50,3)+.014*pile
// A mat of short fibres, straight and any way, brushed now to this side and now
// to that. `cardtable` has some that stand up.
mat felt color=rgb(.115,.16,.085) fabric=(280,.45)
  stock = .3,.1,1
  q = p+.03*sfbm(p*6,2)+id*9
  hair = clamp(scratch(q*2.7,2,1)+.8*scratch((q.x*3.1-q.z*1.9,q.y*3,q.z*3.1+q.x*1.9)+31,2,1))
  mat_ = sfbm(q*(15,9,15),2,.7)
  way = smooth(-.22,.22,sfbm((p.x*.10+p.z*.05,p.y*.1,p.z*.22-p.x*.03)+id*50,3))
  nap = sfbm(p*1.1+id*50,3)
  color = color*(.86+.16*mat_+.07*nap)*(.93+.14*way)*(1+.75*hair*(.85,1,.9))
  rough = .95
  spec = .1
  sheen = .14+.10*way+.30*hair
  bump = .006*hair+.004*mat_+.012*nap

// Tufts of yarn, each with its own shade and its fibres its own way.
mat carpet color=rgb(.25,.19,.13)
  stock = .3,.1,1
  c = p*2.6+.3*sfbm(p*1.6,2)
  d = cells(c)
  one = cellid(c)
  way = (cos(6.3*one),.5,sin(6.3*one))/1.12
  w = c*11
  yarn = sfbm(w-.92*way*dot(w,way)+one*50,2,.7)
  color = color*(.75+.5*one)*(.35+.85*smooth(.9,.05,d))*(1+.5*yarn)*(1+.15*sfbm(p*.1+id*50,4))
  rough = .95
  spec = 0
  sheen = .8
  bump = .16*(1-d^2)+.018*yarn
// Brown, creased, and paler where it rubs. `nub` is how coarse its grain is, in
// cm.
mat leather color=rgb(.155,.075,.040) nub=.15
  stock = .9,.3,2
  fabric = 700,1.2
  k = crack(p/nub+.35*sfbm(p*.24/nub,2))
  use = sfbm(p*.2+id*50+31,5)
  crease = smooth(.78,1.0,ridge(p*(.35,.9,.35)+id*50,4))*smooth(-.2,.45,sfbm(p*.3+7,2))
  color = color*(1+.25*use)*(.80+.24*smooth(0,.3,k))*(1+(.9,.7,.5)*smooth(1,5,curve+.6*use))*(1-.25*crease)
  rough = .38-.08*use+.08*smooth(.3,0,k)
  haze = .2
  bump = nub*.07*smooth(0,.4,k)-.02*crease+.02*use
// Leather with a nap: soft and dull.
mat suede color=rgb(.165,.10,.055)
  stock = .8,.2,1.5
  nap = sfbm(p*.55+id*50,6)
  color = color*(1+.3*nap)
  rough = .95
  spec = .15
  sheen = .7
  bump = .01*nap+.005*sfbm(p*14,3)

// ---- Paper, paint, plastic and the like.

// White paper.
mat paper color=rgb(.80,.79,.75)
  stock = .7,1.2,3
  pulp = sfbm(p*(5,5,5)+1.2*sfbm(p*3,2),4)
  color = color*(1+.035*pulp+.02*sfbm(p*.3,3))
  rough = .82
  bump = .0014*pulp+.03*sfbm(p*.12+id*50,3)
// Old paper, yellow-brown and blotched.
mat parchment : paper color=rgb(.70,.56,.36)
  color = color*(1+.12*sfbm(p*.2+id*50,6)*(.6,1,1.5))
  through = .3
// Smooth brown board.
mat card color=rgb(.36,.235,.135)
  stock = .7,1.8,5
  pulp = sfbm(p*(2.5,7,7)+id*50,4)
  hair = ridge(p*(5,9,9)+1.5*sfbm(p*3,3),3)
  fleck = smooth(.15,.6,spots(p*(5,9,9)+id*50,3))
  color = color*(.93+.16*pulp+.14*hair)*(1-.28*fleck)
  rough = .86
  bump = .003*pulp+.02*sfbm(p*.15,3)
// Corrugated board, its waves showing faintly.
mat cardboard : card
  bump = bump+.008*sin(uv.x*9)
// Dull plastic, grey-beige unless it has a colour.
mat plastic color=rgb(.55,.53,.49)
  stock = 1.1,1.7,12
  rough = .40+.05*sfbm(p*.8+id*50,3)
  bump = .0016*sfbm(p*16,3)+.006*sfbm(p*.3,2)
// Plastic that shines.
mat glossy : plastic
  rough = .11+.04*sfbm(p*.6+id*50,3)
  haze = .15
  bump = .010*sfbm(p*.4,3)
// White glass with a dull face: bulbs that are out, unless they say what they are of.
mat opal color=rgb(.78,.78,.75)
  rough = .45
// Cast and polished, light goes a little way into it: dice, buttons, keys.
mat resin : glossy color=rgb(.76,.70,.57)
  rough = .13+.03*sfbm(p*.6+id*50,3)
  sss = .5
  radius = (.10,.08,.05)
  bump = .0005*sfbm(p*1.3+id*20,2)
// White packing foam, beads pressed together.
mat foam color=rgb(.80,.80,.79)
  stock = .03,.3,1
  c = p*2.2
  k = crack(c)
  color = color*(.86+.16*smooth(0,.2,k))*(.97+.06*cellid(c))
  rough = .7
  sheen = .2
  bump = .03*smooth(0,.4,k)
// Black and dull: tyres, seals.
mat rubber color=rgb(.026,.026,.027)
  stock = 1.2,.06,2
  color = color*(1+.25*sfbm(p*.6+id*50,5))+rgb(.012,.011,.010)*smooth(-.3,.8,sfbm(p*.2+9,6))
  rough = .66+.08*sfbm(p*.8,3)
  bump = .003*sfbm(p*7,3)
// Candle wax, into which light goes a little way.
mat wax color=rgb(.85,.80,.68)
  stock = .9,1,3
  rough = .34+.10*sfbm(p*.7+id*50,4)
  sss = .8
  radius = (.32,.22,.13)
  bump = .03*sfbm(p*.5,3)
// A smooth bar of soap.
mat soap color=rgb(.74,.73,.62)
  stock = 1,.8,3
  rough = .28+.14*sfbm(p*.7+id*50,4)
  sss = .6
  radius = (.18,.14,.10)
  bump = .04*sfbm(p*.35,3)
// Green stone with clouds, polished; light goes into it.
mat jade color=rgb(.17,.34,.185)
  stock = 3.3,5,80
  cloud = sfbm(p*.4+.5*sfbm(p*.4,3)+id*50,5)
  color = color*(1+.38*cloud*(1.3,.8,1.1))
  rough = .14+.04*cloud
  haze = .12
  sss = .6
  radius = (.12,.2,.12)
// Paint put on with a roller, smooth and not quite dull. `painted` is wood
// under chipped paint.
mat paint color=rgb(.38,.46,.48)
  stock = .7,2.6,14
  roll = sfbm(p*2.4,4)
  color = color*(1+.03*roll+.04*sfbm(p*.08+id*50,3))
  rough = .42+.05*sfbm(p*.5,3)
  bump = .009*roll
// Many coats, polished like a mirror, dark red unless it has a colour: boxes,
// pianos.
mat lacquer color=rgb(.19,.012,.009)
  stock = .8,2.6,16
  color = color*(1+.12*sfbm(p*.3+id*50,3))
  rough = .4
  coat = 1
  coatrough = .03+.03*sfbm(p*.4+9,4)
  haze = .08
  bump = .006*sfbm(p*.5,3)
// Metal paint under a clear coat, dark blue unless it has a colour.
mat carpaint color=rgb(.035,.075,.19)
  stock = 7.8,5.1,60
  metal = .75
  color = color*(1+.12*sfbm(p*22,2))
  rough = .34
  coat = 1
  coatrough = .025
  bump = .0012*sfbm(p*2.5,3)
// Paper for a wall, with stripes of `print`.
mat wallpaper color=rgb(.56,.54,.44) print=rgb(.37,.39,.29)
  stock = .7,1.2,3
  s = abs(fract(uv.x/7)-.5)*7+.03*sfbm(p*4,3)
  ink = smooth(1.05,.98,s)+smooth(1.38,1.43,s)-smooth(1.57,1.62,s)
  pulp = sfbm(p*5,4)
  color = mix(color,print,ink*(.9+.2*pulp))*(1+.04*pulp+.05*sfbm(p*.03+id*50,4))
  rough = .82-.1*ink
  bump = .002*pulp+.003*ink+.012*sfbm(p*.2,3)

// ---- Treatments, for any material.

// Traces of use on everything that is not declared clean: gloss wiped in
// strokes, each object its own way, colour that drifts, edges rubbed dull and
// a shade darker, a little dust and lint on what faces up, and no two objects
// quite alike. Roughness changes in proportion, so that the sun does not turn
// faint smudges into camouflage.
mod everyday k=1
  a = 6.3*id
  drift = sfbm(p*.11+id*40,3)
  q = (p.x*cos(a)+p.z*sin(a),p.y,p.z*cos(a)-p.x*sin(a))+2.5*drift
  use = (.7*drift+.4*sfbm((q.x*.10,q.y*.9,q.z*.9)+id*40,4))*(1-.35*metal)
  rub = k*smooth(.8,5,abs(curve)+2.2*use)
  lint = smooth(.25,.8,spots(p*4+id*40,3,.8))*smooth(.05,.4,use)
  dust = k*clamp(up)^3*(.04+.05*use+.2*lint)
  color = color*(1+k*((.10,.075,.05)*use+(.06,0,-.06)*(id-.5))-.10*rub)
  color = mix(color,rgb(.36,.33,.29),dust)
  metal = metal*(1-dust)
  rough = rough*(1+.4*k*use)+.2*dust+.10*rub*(1-rough)
  coatrough = coatrough*(1+.4*k*use)+.03*k*clamp(use)+.2*dust+.10*rub

// A top where people sit and work: besides all that, hairlines where things
// were pushed about, lanes that a cloth left dull, and the ring of a wet glass
// that stood off the middle. Only what lies flat has them.
mod used k=1 : everyday
  flat = k*smooth(.8,.97,up)
  lane = sfbm((len(p.x+40*(id-.5),p.z-65)*.28,p.x*.015,id*40),3)
  hair = scratch(p*.19+id*9)+.7*scratch(p*.31+id*9+7)
  at = (p.x-9-14*hash((id*97,1)),p.z+10*hash((id*97,2)))*if(hash((id*97,3))>.5,1,-1)
  ring = smooth(.13,.03,abs(len(at.x,at.y)-3.5-.03*sfbm(p*.9,2)))*smooth(-.25,.35,sfbm(p*.33+id*9,2))
  // Where hands and sleeves rub, the edge has lost its shine and its stain.
  rim = k*smooth(1.2,3.5,curve)*smooth(-.12,.3,sfbm(p*.9+id*9,3))
  color = mix(color*(1-flat*(.05*lane+(.06,.08,.10)*ring)),pow(color,.72),.8*rim)
  rough = rough*(1+.45*flat*lane)+flat*(.10*hair+.10*ring)+.1*rim
  coatrough = coatrough*(1+.45*flat*lane)+flat*(.10*hair+.10*ring)
  bump = bump-.0006*flat*hair-.004*rim

// Without the traces of use that everything else gets.
mod clean

// Water fills the relief and, in anything porous, darkens and deepens the
// colour, by what light trapped under the surface loses on its way out.
mod wet k=.8
  m = smooth(.3,.7,.5+.6*sfbm(p*.3+id*20,5)+1.2*(k-.5)-.05*curve)
  porous = m*(1-metal)*(1-coat)*smooth(.25,.6,rough)*.47
  color = color*(1-porous)/(1-porous*color)
  bump = bump*(1-.85*m)+.004*m*sfbm(p*.8,2)
  coatrough = mix(coatrough,.03,m)
  coat = max(coat,.5*m)

// Cold glass in warm air: beads of dew up to a height, usually that of the
// drink, and tracks where some have run down. Some are still on their way, by
// fits and starts, a heavy drop at the head.
mod misted high=999 k=.5
  a = p*2.5
  c = p*7+7
  big = step(.5-.4*k,cellid(a))*(.22+.36*fract(cellid(a)*37)^2)
  low = .24+.3*fract(cellid(c)*37)^2
  dome = max((sqrt(max(1.7*big*big-cells(a)^2,0))-.84*big)/2.5,(sqrt(max(1.7*low*low-cells(c)^2,0))-.84*low)/7,0)
  turn = atan(p.z,p.x)*2.6
  lane = (floor(turn),floor(p.y/7),id*97)
  side = fract(turn)-.5+.06*sin(p.y*1.9+lane.x)+.03*sin(p.y*4.7)
  way = fract(p.y/7)-hash(lane+50)
  long = if(hash(lane+21)>.3,.12+.07*t+.03*sin(t*2.6+9*hash(lane)),.6)
  here = step(.45,hash(lane))
  run = here*smooth(.15,.10,abs(side))*step(way,0)*step(-long,way)
  head = here*max(sqrt(max(.06-(side*1.4)^2-((way+long)*7)^2,0))-.13,0)
  bump = bump+.65*max(dome*(1-run),head)*step(0,p.x*n.x+p.z*n.z)*smooth(high+.2,high-.4,p.y)

// Settles on what faces up and in hollows, wiped off the edges.
mod dusty k=.5
  w = sfbm(p*.2+id*20,5)
  grain = sfbm(p*11,3)
  m = clamp(k*(.08+.92*clamp(up))*(.95+.15*w+.3*grain)-.3*smooth(1,6,curve)+.3*k*smooth(-.2,-2,curve))
  color = mix(color,rgb(.40,.355,.295)*(1+.2*grain),m)
  metal = metal*(1-m)
  clear = clear*(1-m)
  coat = coat*(1-m)
  rough = mix(rough,.95,m)
  sheen = mix(sheen,.25,m)

// Rubbed away where hands and corners meet it, with scuffs and edge knocks.
// Metal is too hard to wear pale and takes only shallow marks.
mod worn k=.5
  soft = 1-metal
  w = sfbm(p*.6+id*20,6)
  m = clamp(1.6*k*(smooth(.3,4,curve+1.6*w)+.3*smooth(.1,.7,w)))
  scuff = clamp(k*(scratch(p*.35+id*20)+.7*scratch(p*.85+id*20+7))*smooth(-.15,.55,w+.15*curve))
  knock = clamp(1.6*k*smooth(.35,2.2,curve+.35*w)*smooth(.12,.48,sfbm(p*1.1+id*20+slow(.45*sfbm(p*2.6+id*20,3)),3)))
  pale = dot(color,(.3,.6,.1))*.6+.05
  color = mix(color,color*.75+pale,clamp(m+.45*scuff)*soft)*(1-.25*knock*soft)
  coat = coat*(1-.8*m)*(1-.6*scuff)
  rough = mix(rough,.55,.6*m*soft)*(1+.3*m*metal)+.22*scuff+.18*knock*soft
  bump = bump+.0025*m*sfbm(p*6,3)*(.3+.7*soft)-.0045*scuff*(.35+.65*soft)-.010*knock*(.15+.85*soft)

// Hairlines every way, a few of them deep.
mod scratched k=.5
  s = scratch(p*.16+id*9)+scratch(p*.23+id*9+7)+.7*scratch(p*.37+id*9+19)+.7*scratch(p*.53+id*9+31)+.5*scratch(p*.9+id*9,3)
  color = mix(color,color*.75+.15,.8*k*s*(1-metal))
  rough = rough+.4*k*s
  coatrough = coatrough+.4*k*s
  bump = bump-.004*k*s

// Spilled in drops and pools and dried: darkest at the edge.
mod stained k=.5 stain=rgb(.215,.115,.05)
  c = (p+.7*sfbm(p*.35,5))*.14+id*30
  one = cellid(c)
  r = .12+.38*one
  in = r-cells(c)
  m = smooth(-.012,.012,in)*(.30+.25*sfbm(p*.5,4)+.55*smooth(.07,0,in))*smooth(0,.06,crack(c))
  m = m*step(1-1.1*k,cellid(c+50))
  color = mix(color,color*stain*3.4,m)
  rough = rough+.1*m
  coatrough = coatrough+.15*m

// Etched: dull where it was a mirror; through glass one sees light and no
// shapes.
mod frosted k=.5
  rough = max(rough,.27+.25*k)+.03*sfbm(p*2,3)
  coatrough = max(coatrough,.3+.3*k)
  bump = bump+.0015*sfbm(p*14,3)

// Smoother, so that it mirrors more.
mod polished
  rough = rough*.25
  haze = haze*.2
  coatrough = coatrough*.5
  bump = bump*.35

// Fine parallel scratches along u: around turned things, along flat ones.
mod brushed k=.7
  s = .7*sfbm((uv.x*.1,uv.y*24,id*30),4,.8)+.6*sfbm((uv.x*.05,uv.y*5,id*30+7),3)
  aniso = k
  haze = haze*.6
  rough = max(rough,.14+.13*k)+.09*s
  color = color*(1+.11*s)
  bump = bump+.0005*s

// Runs cracks through the surface, more and wider ones the higher the number.
mod cracked k=.5
  w = p+.22*sfbm(p*1.1,4)
  wide = (.02+.05*k)*(1+.9*sfbm(p*.4+id*20,3))
  gap = crack(w*.3+id*20)
  l = smooth(wide,wide*.3,gap)
  fine = smooth(.035,.008,crack(w*1.1+id*20))*smooth(0,.5,sfbm(p*.3+5,4)+k-.5)
  color = color*(1-.85*l)*(1-.55*fine)
  rough = mix(rough,.9,l)
  coat = coat*(1-l)
  bump = bump-.10*l-.015*fine-.02*k*smooth(.14,0,gap)

// A film of grease that shines in patches.
mod oily k=.5
  w = sfbm(p*.16+id*20,5)
  m = smooth(0,1,.5+.8*w+1.2*(k-.5))
  color = color*(1-.17*m*(1-metal))
  coatrough = mix(coatrough,.15*(1+.5*sfbm(p*(.3,1,.3),4)),m)
  coat = max(coat,.7*m)

// Whole prints where a hand has been. Their ridges, half a millimetre apart,
// run around a core and down one side of it; a finger that slid or hardly
// touched has left some of them, or none. Grease scatters light every way, so it
// shows as a veil and hardly as a blur.
mod fingerprints k=.5
  row = floor(uv.y/2.1+id*13)
  c = (uv.x/2.3+9*hash((row,id*97)),uv.y/2.1+id*13)
  i = (floor(c.x),row)
  at = (fract(c)-.5)*2.2-(hash((i,5))-.5,hash((i,7))-.5)
  turn = 6.3*hash((i,3))
  a = at.x*cos(turn)+at.y*sin(turn)
  b = (at.y*cos(turn)-at.x*sin(turn))*.72
  touched = clamp(k+1.4*sfbm((i.x*.3,i.y*.3,id*50),2)-.1)
  print = smooth(1.05,.6,len(a,b)/(.5+.22*hash((i,17)))+.45*sfbm((a*1.9,b*1.9,turn+7),4))*step(hash((i,11)),touched)
  leg = min(b+.12,0)
  side = a+(1.1*leg+.3)*leg*(1-2*step(.5,hash((i,19))))
  round = len(side,1.2*max(b+.12,0)+.08*leg)
  ridges = smooth(.12,.38,abs(fract(round*20+2.2*sfbm((a*2.1,b*2.1,turn),3)+.5*sfbm((a*8,b*8,turn),2))-.5))
  slid = smooth(-.12,.28,sfbm((a*1.7+3,b*1.7,turn+3),4)+.5*(hash((i,23))-.5))
  grease = print*mix(.3+.7*ridges,.45,slid)*(.55+.45*hash((i,13)))
  color = color*(1-.10*grease*(1-metal))
  haze = haze+.4*grease
  rough = rough+.08*grease
  coatrough = coatrough+.22*grease

// The film that a wiper, a cloth or running water leaves on a pane, in upright
// strokes: it glows around lamps and lies as a veil over what is dark.
mod smeared k=.5
  q = (p.x+.1*sfbm(p*.6,2),p.y+p.z,id*50)
  fine = sfbm((q.x*11,q.y*.3,q.z),4,.65)
  wide = sfbm((q.x*2.2,q.y*.10,q.z+4),3)
  thick = smooth(-.25,.5,.6*fine+.75*wide)*(.45+.55*smooth(-.3,.4,sfbm((q.x*.3,q.y*.22,q.z+8),2)))
  haze = haze+k*(.1+.6*thick)
  bump = bump+.0018*k*sfbm((q.x*9,q.y*.10,q.z+2),3)

// Cushions of fine tufts, dark between them. They bend the surface, so where
// they grow hangs on p alone; up is not the same before and after.
mod mossy k=.5
  w = sfbm(p*.2,7,.6)
  m = smooth(.35,.65,.55+.7*w+1.2*(k-.5))
  cushion = smooth(.75,.1,cells(p*.7+.35*sfbm(p*.8,3)))
  tuft = sfbm(p*9,3,.7)
  color = mix(color,rgb(.060,.088,.014)*(1+.9*sfbm(p*.9,5))*(.35+.9*cushion)*(1+.8*tuft),m)
  metal = metal*(1-m)
  coat = coat*(1-m)
  rough = mix(rough,.95,m)
  sheen = mix(sheen,.7,m)
  bump = mix(bump,.05*tuft,m)
  displace = displace+m*(.08+.32*cushion*(.7+.8*sfbm(p*.4,3)))

// Lies on what faces up, on steeper things the more there is. The white goes
// further down than the lift, to cover the sides of the layer.
mod snowy k=.5
  from = .9-.8*k
  rag = .25*sfbm(p*.5,5)
  m = smooth(-.06,.14,up+rag-max(.15,from-.35))
  color = mix(color,rgb(.86,.88,.90),m)
  metal = metal*(1-m)
  coat = coat*(1-m)
  clear = clear*(1-m)
  rough = mix(rough,.5,m)
  bump = mix(bump,.05*sfbm(p*2,5),m)
  displace = displace+k*smooth(0,.2,n.y+rag-from)*(1.2+.6*sfbm(p*.25,3))

// Eats in from patches and edges, with a brown bloom running ahead of it.
mod rusty k=.5
  w = sfbm(p*.2+id*20,8,.6)+.9*(k-.5)+.04*curve
  m = smooth(0,.14,w)
  bloom = smooth(-.28,.05,w)
  r = sfbm(p*1.7+id*20,6,.6)
  scab = floor(r*4)+smooth(0,.3,fract(r*4))
  crust = mix(rgb(.10,.032,.012),rgb(.36,.135,.04),smooth(-.4,.5,r))*(1+.4*sfbm(p*7,3))
  color = mix(color*(1-(.35,.55,.7)*bloom),crust,m)
  metal = metal*(1-m)
  coat = coat*(1-bloom)
  rough = mix(rough+.25*bloom,.94,m)
  bump = bump*(1-m)+m*(.025*scab+.012*sfbm(p*5,4)+.02)

// Verdigris: brown first, then green out of the hollows and down from the top.
mod patina k=.6
  w = sfbm(p*.16+id*20,8,.6)-.10*curve+.15*up+1.1*(k-.6)
  m = smooth(-.15,.45,w)
  color = color*(1-(.35,.55,.6)*smooth(-.7,0,w))
  color = mix(color,rgb(.155,.30,.235)*(1+.3*sfbm(p*1.8,5))+rgb(.10,.10,.085)*smooth(.1,.8,w),m)
  metal = metal*(1-m)
  rough = mix(rough+.12*smooth(-.7,0,w),.9,m)
  bump = bump+.010*m*sfbm(p*3,5)+.006*m

// Straw, purple and blue: the oxide a flame leaves on steel or titanium.
mod heated k=.5
  film = (40+420*k)*clamp(.55+.8*sfbm(p*.16+id*20,3))
  color = color*.9
