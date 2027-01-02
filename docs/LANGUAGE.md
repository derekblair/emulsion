# Bask on one page

One statement per line, blocks by indentation, `//` comments, no spaces inside
an argument (`at 3,h*2`). What is not said gets a photographic default:
exposure, focus, wear, handling, layout, sound. So say little.

```
table walnut                  // outside a shot: in every shot
  mug with coffee 85%         // indented: stands on the table
    steam on mug
  plate behind mug
    scatter 9 blueberry       // on the plate
light window left
shot 4s 85mm f2 on mug close low push 10%
shot 3s 35mm on plate wide high left orbit 20
  sun 18:10                   // only in this shot
```

**Units** cm unless marked (`mm m km inch foot g kg ml l`). y up, x right, z towards
camera; `t` is seconds into the shot.
**Things** `name [value..] [material] [colour] [key value..] [where]`, in any
order. `cup = mug blue` names one. A colour is a word or `#a33`. Any material fits any
thing (`mug glass`), with settings (`oak color #a97 rough .3`) and treatments (`steel worn
dusty .4`). `em words` lists all; `em words mug oak` explains.
**Where** `on in under above left right front behind beside X`, `gap 2`; `at x,z`
from the middle of what it stands on, `at x,y,z` with y above that; `turn 30`
(clockwise from above) `tilt 5 scale 1.2 tall 20`. The rest find a free spot.
**Many** `row 5`, `grid 4x3`, `ring 8 radius 20`, `stack 4`, `scatter 30`, `pile
12`, before a thing or a block; `bunch 9 tulip` in a vase.
**Life** `drop 12 berry over 2 from 20` falls into place, `pour honey on
pancakes`, `pour coffee in mug after 1 for 3`, `steam on mug`, `smoke on candle`,
`drape linen on table`. Values may use `t`, `ease(1,3)` (0 to 1), `key(0,0, 2,30)`, `2..5`
(random).
**Place** one word, furnished and lit: `room` (by the window; the default),
`den` (at dusk; the default with a `light` of your own), `livingroom kitchen study bathroom attic cafe workshop garden`,
`bar street` at night, `studio`, `void`. Small things stand on its table unless
you bring one. Outdoors: `ground grass|sand|snow|leaves..` to the horizon, with
`hills dunes mountains lake`, `sea`, `meadow`, `forest birch`, `tree pine 12m`;
`wind 3 left`, `snowfall rainfall`.
**Light** `sun 17:30`, `sun dawn|golden|sunset|dusk|high back left`, `moon low`, `sky
clear|partly|torn|cirrus|overcast|night`, `haze 80m`; `light window left`,
`light left high soft warm -1` (side, height, size, colour, stops). A `candle`
burns by itself (`candle red`).
**Camera** on the `shot` line: lens, stop; `on X`; `macro close medium wide` or
`fill 70%` of the height; `top high low` or `up 25`; `left right back` or `around
40`; moves `push pull orbit truck rise pan tip zoom`, each with an amount (`push
20%`, `truck left 30cm`, `orbit 40`) spread over the shot; `focus X` (a thing, a
point or cm), `rack A B 1..2.5`, `roll 5`, `handheld`. Exact: `from x,y,z to x,y,z`; with
`on X` aims at X. y counts from the place's table, or the floor outdoors / with your own
table (74 high) or >110x50x90.
**Look** on a shot or for the film: `look kodak|fuji|cinestill|noir|digital`, `moody
bright faded warm cool`, `ev -.5`, `grain`. `fade in 1s`, `fade out 1s`.
**Titles** `title "MORNING" "a film about coffee"`, `low top left`, `serif`, `1..3s`.
**Sound** What falls, splashes or is poured is heard, as are wind, sea or room until
`sound rain 40%` replaces them; `sound none`; `music piano strings calm tempo 72`.
**Rules** `must` checks your own rules in `em check` (broken: `!` and exit 3; kept: one
word; changes no picture): `must mug on table`, `must ball in cup at 3s`, `must mug touch
vase`, `must gap a b > 2cm`, `must size a < 80cm`, `must weight a < 400g`, `must holds a > 250ml`, `must see a > 20%`.

`em check film.em` checks shots (`!` is a mistake, else `ok`), `em look film.em` shows
them (`--at 1.5,4`, `--plain`, `--quick`), `em render film.em` renders, `em save film.em
a.glb` exports; `em help look` for more.

More: `em card nature`, `physics`, `scene`, `picture`, `sound`, `modelling`,
`materials`, `files`. `em words` tells of single words from them too: sow fetch swell
crowd land brook, contrast saturation white ev100 bloom, birds clock splash, rate
loose, cover group follow, box ball cyl tube lathe extrude bulb panel lumens kelvin
text, rgb rnd smooth noise.

## nature

Outdoors to the horizon and what grows, blows and falls there.

**Ground** `ground grass` (or `sand soil snow moss leaves gravel shingle asphalt`,
any material). Landforms are treatments: `ground sand dunes`, `ground grass
hills`, `mountains` (around an open valley); `ground grass lake`, `ground sand
beach` and `ground grass cliffs` have water ahead of the origin, `ground leaves
brook` a stream that passes on the right, and with `waterfall` it comes over a
ledge 3 m high ahead. `ground asphalt puddles .5` is wet, and `rained` leaves
rings of rain on it, as on a `sea rained`. Hedges, a farm and firs on the heights
close the view, a belt of `woods` closes it nearer by (`woods 60m`: so far off),
`bare` ground is empty. Grass is as tall as `high 40`, `lush` if full of sap, and
`dewy` in the morning. A shot of nothing but the land looks out to the horizon as
somebody does who stands there (`low` near the ground, `high` 10 m up, `around 90`
the other way).
`land EXPR(p) [material]` is the bare surface, with `eroded(p/40000)` for worn
heights. `sea` is open water with waves for the wind (`sea fetch 5 swell 0`: 5 km
of water upwind, no old waves), at height 0 (`at 0,-300,0`: lower); land stands
out of it, whose origin is at 0. `ship` is a coaster for its horizon. `pool 900
800` is a swimming pool with sunlight on its floor, `stir 2` with higher waves,
`swept` without the needles that blew in.
**Plants** `meadow` is grass with flowers (`meadow poppy`: a red field), `forest`
(`birch|pine|fir`) a wood of all ages with ferns, bushes and what fell. By
themselves: `tree birch|pine|fir|palm 12m` (`crowd .6`: with a narrower crown, except
the palm), `bush fern tuft tallgrass reed litter` (`tree bare`, `bush bare` in winter),
`trunk` (a tall pine, bare below), `rock 30 mossy .5` (radius; `granite|basalt|slate|limestone|sandstone`) and `stones`; flowers
`daisy poppy tulip rose cornflower buttercup sunflower` in any colour, with a `head`
to look at (`close on f.head`); `sunflower stage .1` is a bud, `stage 1` ripe; `tuft
h 18 beads` has dew along its blades. `sow tuft every 6 where EXPR(p) to 50m` covers
land with copies of anything (`vary .6` for old and young, `face 0` all turned one
way, `sway 0` out of the wind), fine near the lens and coarse far away.
**Air** `wind fresh left` or in m/s. `snowfall rainfall leaffall motes fireflies`
fill the air around the camera (`thick 2`: twice as many); `fall ball .4 gold
every 40 speed 90` does so with anything: cm between neighbours and cm/s, optional
`flutter 8` (cm to the sides), `spin .5`, `to 20m`, `where EXPR(p)`. `rainpane 60
40` is a window to look out through, with rain running down its far side (`runs
0`: only clinging to it, `wind 30` slanting, `greasy 1` in steep drops, `drawn .5`
out by the wind of a train, `smeared` by a cloth).

## physics

**Loose** `loose` frees a thing until something hits it, `push 90,0,0` (cm/s)
and `spin` set it going. `drop 12 berry on bowl from 20` throws a handful as one
sitting there would, `over 2s` several; one thing alone falls straight down, and
`from -20,15,5` is where the hand is. What falls comes to rest where one would
put it: `drop apple beside plate`, `left`, `behind`, `at 12,5`, or on a free
spot, and moves nothing in other shots. Optional `after 1s`, `bounce .6` (else as
its material does). A `pile` has come to rest. What falls into a drink splashes,
and floats or sinks by the weight of its material (`stock .5,1,1`: g/cm3 comes
first); with `after -3s` it is in there when the shot begins.
**Pouring** `pour honey on pancakes` (`syrup chocolate caramel cream batter
paint`, or any material; `visc` in Pa s, and how deep it goes into what it lies
on is that one's `soaks` in cm) runs from 14 cm above, or `from 5,20,0` (`from
3*sin(t),20,0` swings the spout), as fast as suits the size, or `rate 8` ml/s,
`after 1s`, `for 3s`; `after -2s` starts under way, and with `rate 10 after -4s`
honey runs down the front from the first frame on. It covers what lies there and
strings down from what is held in the air (`honey_dipper tilt -35,0 at 0,14,0`).
A cup, bowl or glass fills up (`with water 70%` fills it before, `with soda 70%`
sparkles), with waves and bubbles; `pour milk in mug` clouds the coffee. `pour
wine in glass from bottle` shows what it comes out of, held over the glass
(`turn 90`: from another side; `kettle`, `jug`, any object of yours: out of the
part it calls `mouth`, or over its rim).
**Steam** `steam on mug` and `smoke on candle`: `thick 2`, `tall 30`, `draft
20,0,0` (cm/s), `after`, `for`, `from` a place over the thing, a colour for smoke.
**Cloth** `drape linen on table` (`drape silk 60,40`: its size; `rumpled 2`, 0 is
ironed) hangs, folds and carries what comes later; any material will do, `fabric
190,.12` is weight (g/m2) and stiffness. `drape linen 45,65 net .85` ties its points
that far apart, which is soon done, `held 21,56,-31` hangs it up by a point (x,z from
its middle, y how high), `dropped` lets go of that, and `gathered 24` lays it down in
folds, so wide all in all. `curtain sheer 150 230` (`full 1.9`)
stirs in the draught of a room, `flag silk 90 60` flies, and `wind 1 back` moves
both; `hang linen 120,220` is the cloth alone, held on top or, with `side`, on
its left.

## scene

**Copies** `row 5 gap 3 cup turn 40` turns every cup, `row 5 turn 40 cup` the
row, and a `stack` carries what is indented under it. `cover 90 seed` sets copies
into the surface of what it is indented under (`press .05` deep, `spiral` as
plants grow, `where EXPR(p)`). `fur` grows hair or animal fur directly on what it stands under (or `fur on head`),
taking any colour (`fur cream`) or material (`tabby`, `hair`, or your own) with
optional fields `length`, `thick`, `density` (hairs per cm2, or `count`), `lie`
(a 3D direction), `lift`, `curl`, `clump`, `guard` (0 to 1), `where`, `whorl
x,y,z[,spin[,r]]`, and `part x,y,z[,nx,ny,nz[,w]]`; in a material `uv.x`
runs root (0) to tip (1) and `uv.y` marks guard hairs (1) from underwool (0). `group turn t*20` moves the things in its block,
placed by coordinates, as one. `for i 10`, `if a>b`, `else`. `.9..1.1,1,.9..1.1`
is random by axis. Chance is the same in every shot: `bunch 9 tulip in vase`
gives one bouquet.
**Print** `tin packet cereal_box milk_carton jam_jar spice_jar newspaper leaflet receipt
calendar postcard`, `books 9`: another each time; `tin say "Marlow"`, `tin kind 1` (peas).
**Soft things** each lie as they fell: `droppedtowel`, `railtowel` over a rail,
`hungtowel` and `apron` on a hook (any cloth: `railtowel denim`); `crumpledpaper`,
`letter` (folded in three), `wastepaper` (a ball of it); `paperbag`, `breadbag`,
`fruitbag`, `sponge`, `seatcushion`. `sheet 21,30 paper crumpled 1.4 seed 3` crumples
any sheet (thick paper more roundly: `soft 6`), `folded long 30` folds it.
**Light** `sun up 35 around -110`, `moon -20` (none, under a `sky night`: no clouds
then), `sun 7` (7 degrees up), `sky broken|cumulus|hazy`, `sky torn .5` (half as hazy
as a clear day), `haze 80m` (mist that takes half the light over 80 m: less is
thicker), `haze 80m low` (near the ground), `haze 80m high 25m` (half as thick every
25 m further up),
`light at x,y,z on mug`. Fixtures have a shape to be mirrored:
`light window|softbox|strip|dish|lantern|desklamp|candles|garland|chandelier|neon|
tv|fireplace|streetlamp|headlights left`. Lights stay where the shot begins and
light the place as well.
**Places of your own** `set yard lux=900` in place of `def` (see `modelling`): it
stands around an empty middle, `stand = table oak` in it carries small things, its
own `sun`, `sky` and `haze` are what is outside, and `lux` is the light it gives
the subject. `shade = group turn sin(t)` stands between its light and the subject,
out of the picture: what sways there sways as shade. It may name another place to
build on. `fixture ring` makes one for `light ring left`: modelled behind a
subject at the origin, facing it, at its natural distance; with `up=30` it hangs
that high above the subject, with `unseen=1` the camera sees it only behind the
subject, and mirrors always.
**Values** set at the top (`w = 12`) reach your own things and materials too; a
shot may set its own. `osc(hz)` swings between -1 and 1.
**Limits** Of one shot: 200000 things, 16 million triangles (4 million in one shape,
500000 in all that one line joins or cuts; copies cost little), 1000 things that fall, 100
that flow, smoke or are cloth, one land and one sea; a liquid flows for 120 s. A formula is
as long as 200 noises.

## picture

`film 1920x1080 24fps` is the default. **Camera** also `on watch.face` for a
part named inside a `def`, `far`, `sink`, `shift .2,0` (the subject a fifth of the
picture to the right; the second number is upwards), `still` (without the slight
unrest), `on X follow` (goes along as X moves), `anamorphic`; `eye level`, `front`,
`side`; a `camera` line in the shot's block.
`flight 1ns` in a shot shows light on its way: a second of the film is a nanosecond, in
which light goes 30 cm (`ns us ms`). The lamps go on as the shot begins, and everything
is seen when its light has come, in a mirror last; `flight 1ns off after 4s`: they go
out then. Nothing else may move. A lamp that is out is of white glass, or as its line
says: `bulb 3 glass`.
`lens 7` puts on another lens: 1 to 99 differ in what lamps out of focus show of
them, such as rings, corners, scratches, dust and coloured rims.
What is not said is judged by what stands there: height, side, lens and stop, and
how far off the middle the subject goes. A side in words gives way a little where
outlines touch; `around 0 shift 0` is square and centred. `turn 0` lays something
straight that says no place.
**Look** stocks `kodak fuji cinestill noir vintage documentary`, or `digital` for a
sensor in place of film: crisp, white where it is full, with noise for grain. Leanings `moody
bright soft punchy faded warm cool mono clean`, `contrast 1.2` and `saturation .8` (1
is neutral), and `grain bloom halation ghost vignette` with a value (1 is plenty).
`sharpen 1` makes it as crisp as cameras for snapshots do, `2` twice so; unsaid, nothing does.
`white 5600K` is the light that comes out white (daylight; lamps have 2700K). `ev100
12` is the brightness it is exposed for (15 in sunshine, 5 in a room by lamplight).
Unsaid, both are measured, but outdoors white is 5400K, and 3900K by moonlight.
**Titles** further lines are smaller; `low top left right`, `small large huge` or
`size 8%` (capitals, of the height), `serif light bold`, a colour, `1..3s`, `fade
.5`, `on black`. Without a place or a colour they go where the picture is calm,
dark on what is pale. Written between shots one lies over the next, or `on black
4s` is a card of its own there, first and last in the film too.

## sound

`sound` plays `rain sea wind fire stream birds lark crickets bees room cafe city clock
steps pour thunder drip splash clink page cloth bell`: `sound clink glass 1.2s 3s`, `sound
pour 1..3s`, `sound drip every .8s`; a number is dB, plus `soft loud near far left
right muffled`. Written inside a thing or `def` it comes from there. Wind, the sea or a
room is heard by itself until a sound of weather or place is named: `sound birds` and
`sound wind` for both. What knocks together, splashes or is poured is heard without a
word; `sound none` stops that.
`music [piano strings guitar bass bells] [calm sad hopeful dark warm playful]`,
optional `tempo 80` and `"Dm9 G13 Cmaj9"`; its beats settle on the cuts.

## modelling

A thing of your own stands on y=0, front towards +z; what lies lower (roots, a
puddle) is let into whatever carries it:
```
def vase h=24 r=7 : porcelain           // default material
  lathe 0,0 r*.5,0 r,h*.4 r*.35,h*.85 r*.5,h shell .4 smooth
vase 30 celadon
```
A parameter may be text: `def crate say="FRAGILE"`, used as `crate say "GLASS"`;
or off until it is named: `def crate open=off dusty=off|.5` for `crate open`, `crate
dusty` (.5) and `crate dusty .2`. A variable of your own that is called like a switch
sets it: `bold = say=="A"`, then `text say 3 bold`.
A parameter called `kinds` (`def berry kinds=6`) limits how many different
copies there are; copies of a kind share their shapes. `def book cover=leather :
cover` makes that parameter the main material. A setting of the material wins
over a variable of the same name: `ball r ripe ripe`.
**Shapes** `box w,h,d round r`, `ball r`, `cyl r h top r2 hole r`, `disc r`, `sheet
w,d`, `lathe r,y .. round r`, `extrude x,z .. height h hole r`, `tube x,y,z[,r] .. radius r
flat 1`, `band x,y .. width w thick t` (a strip: pages, straps), `cog n r h`
(teeth; with `mate 20 rim w` the ring for a wheel of 20), `thread r h
pitch p` (with `wall w` its nut), `bead .4,.3,.2` (water on what it lies on: length,
width, height; `slope 60 tail .5` where that leans, `uneven .2`), `text "OPEN" 12
depth 2 [serif bold light]` (Latin letters 12 high; `flat` lies down, thin it
looks printed, `within 40` it is set narrower or smaller to fit; `engraved` is a slab with
sunk letters). Points may be a formula in `u`,
0 to 1: `tube cos(u*50),u*9,sin(u*50) radius .2` is a spring. `sweep x,y .. x,y,z ..`
carries an outline, the pairs, along a way, the triples (a fourth number is how large
it is there); `loft x,y,z ..` goes from an outline at one height to that at the next,
or to a tip; both take `corner r smooth`. `hull` goes tight around the things below
it. `join` makes one body of the things below it, `cut` takes out of the first the others,
all closed:
```
cut steel
  box 8,1,5
  cyl 1 1 at 2    // sharp without round .1
  ball 1 brass at -2,.4,0    // brass wall
```
`twist 90` turns the top of any thing against its foot, `bend 45` leans it over to the right
in an arc, `taper .5` makes its top half as wide: by its height, in the order said. `hollow
3mm` leaves only the wall of a closed body, `hollow 3mm open` takes its level top away too;
bodies that run into each other each keep theirs unless joined. `halved` takes away the
front half of a thing (`halved 90` the right one) and shows its inside: `mug halved turn
20`; `mirrored` changes its left and right.
**Holes** go through a `box`, a `cyl`, a `cog` or an `extrude` from top to bottom: `hole .4` in
the middle, `hole 2,1,.4` at x,z, `hole 2,1,5,1,.4` a slot from there to there, `hole
0,0 2,0 1,2` with these corners. Behind it `sunk .8,.5` makes a seat for the head of a
screw, so wide and so deep, `sunk .8` one for a flat head; `ring 6 radius 3`, `row 5
every 2`, `grid 4x3 every 2,3` repeat it: a flange is `cyl 20 4 hole 5 hole 0,16,1.5
ring 5`.
**Formulas** `height w,d EXPR(p,t)`; `solid w,h,d EXPR(p,t)` is matter where negative,
with sharp edges, and walls down to 1/1500 of its longest side (`max(a,b)`, or `solid
w,h,d A B`, is where both are, `min(a,b)` where one of them is, `-a` all but it; `cut C
D inner MAT` takes away where either is positive and shows MAT there; 32 at most;
`rmax(a,b,.2)` and `rmin(a,b,.2)` give the edge between the two an arc of that radius);
`boxed(p,(w,h,d))` and `limb(p,(from),(to),r1,r2)` are such distances, and
`smin(a,b,.2)` lets two flow together: figures, handles, horns. `warp (X,Y,Z)`, in
terms of `p`, bends any shape; `warp = ..` in a treatment bends all that wears it, after
what the ones before it made of `warp`. Angles in formulas are radians, or `cos(30deg)`;
a point where one divides by 0 goes amid those around it.
**Traces** of use belong to every top that people sit or work at; `table walnut
clean` has none. A thing of your own gets them so:
```
def desk w=120 d=60 h=74 : oak
  row 2 gap w-20 box 5,h-3,d-4
  top = box w,3,d round .2 used at 0,h-3,0    // hairlines, dull lanes, a glass ring
  traces 20 breadcrumb on top                 // strewn in handfuls about its middle
  traces 5 waterdrop on top at 30,-10 radius 6
desk 100
```
They are seen, but nothing rests on them or makes room for them. Anything can be
strewn, `traces 9 blueberry on top`; made for it are `breadcrumb saltgrain waterdrop
lint dustfleck soilcrumb dryleaf`. `mod sticky : everyday` is a treatment for what is
used in another way.
**Emitters** `bulb r lumens 400 kelvin 2700`, `panel w,h nits 4000`; `vapor w,h,d
EXPR(p,t)`, with `nits 9000` a flame.

## materials

A colour, material or treatment on the line of a thing holds for all of it that
is made of its main material (behind the colon of its `def`), and for everything
in a thing or `group` that has none; a part that says something itself keeps it.
Parameters come first: `book cover red say "ANNALS"`. One that is a material
takes all of these: `picture frame gold dusty`. A colour on something clear
tints it through, by `depth` cm of it: `tumbler blue depth 1` is deep blue. What
would change nothing, or is said twice, is refused.

Patterns are life size; `marble coarse 2` doubles any of them;
`oak board 20 piece 90` (boards so wide and long), `tile square 15` (cm) and
`linen count 8` (threads per cm) only that part. Your own compute properties
from the point `p`, the surface coordinates `uv` (cm), normal `n`, `up` (1 on top
faces), `curve` (1/radius, >0 on edges), `id`, and `grain`: `p` with x along the
longest side of the thing and y through its thinnest (`endgrain` is 1 where that x
comes out):
```
mat rust age=.5 : steel worn            // inherits
  k = smooth(.6,.75,fbm(p*.8)+age-.5)
  color = mix(color,#6b3518,k)
  metal = 1-k
  bump = .02*k*fbm(p*9)
box 9,6,6 round .3 rust age .6
```
**Properties** `color rough haze metal rimtint spec aniso coat coatrough sheen
film clear through sss opacity glow bump displace ior thin tint depth radius
rank medulla shift azimuth`: most go from 0 to 1, or to 100% (`haze`: share
of a wide skirt around the highlight; `film`: nm; setting `medulla` core
brightness, `shift` cuticle tilt in degrees, or `azimuth` cross-section
roughness switches on cylindrical hair scattering; `displace`, from `p`, `uv`
and `n` only, is real geometry, and `warp`, from the same, where a point goes). `for i 5` repeats the lines below it.
**Colours** in formulas are `rgb(.9,.2,.05)`, shares of light and not codes, and
`hsv(.1,.5,.4)`; `kelvin(2700)` is that of a lamp.
**Functions** `rnd(2,5)` (what `2..5` is outside formulas, `rnd()` from 0 to 1),
`noise fbm ridge` (p, octaves, gain; 0 to 1, `snoise sfbm` sway
about 0), `waves` (water that runs along x, y is its clock), `spots scratch`, `cells` (how far
to the nearest of points strewn one to a unit), `crack` (to the border between
two), `cellid` (a number from 0 to 1 for the nearest), `hash` (another for each
value: of `floor(x)` one per unit), `smooth(2,5,x)` (0 up to 2, 1 from 5 on), `step
mix clamp min max smin rmin rmax abs sin cos len dot norm angle fract floor pow if`, `pick`
(`pick(rnd(3),"A","B","C")` is one of a list, of anything, counted from 0), `slow`
(the number itself, for what gently bends a finer pattern: that then costs less),
operators `+ - * / % ^ < >= == & |` (`-x^2` is `-(x^2)`). Patterns too fine for a pixel turn into their
mean and into roughness.

## files

**Files** `em save film.em nut.stl --only nut` makes a model of what `em check` calls
`nut`, for other programs. Names, materials and copies are in `.glb .gltf .usda .usdz
.dae .x3d .wrl`; in millimetres with z up for printers are `.3mf .stl .amf`; `.obj
.ply .off` are the plain ones, and `.vox` is made of small cubes. A thing that is
closed is one solid there, corner to corner, even if it is put together of several, as a mug
and its handle; you are told what is not closed, and of what is too fine for that. In
`.step`, for programs that construct things, a round hole is one cylinder and a bent
wire one smooth face; there a handle stays a solid of its own, unless `join` makes them one. `--cut 3cm` draws the outlines of what is there 3 cm up: in `.svg
.dxf` for a machine that cuts, where a round hole is a circle, and in `.pdf` for paper,
as large as they are. `em check film.em --make` tells what of it cannot be made or will
break: metal is milled, plastic and plain colour printed.
