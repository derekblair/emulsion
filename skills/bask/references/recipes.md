# Films to start from

Take the nearest and change it. Say little: what is left out gets a sensible default.

`em words` lists things, materials, places and lights (`em words mug oak` for options); `em example` lists films (`em example sunset`). Examples: raindrops `em example sunshower`, field `em example sunflowers`, fur `em example cateye` (`fur cream` under any shape).

A thing of your own, in a studio:

```
studio teal
def flask h=24 : orange lacquer
  lathe 0,0 3.6,0 3.6,h-6 2,h-3 2,h 0,h round .5
  cyl 2.4 3 round .3 oak at 0,h-1,0
flask
light left high soft
shot 4s 85mm f5.6 on flask fill 70% push 10%
```

Something poured, and a closer shot:

```
table oak
  mug
  pour coffee in mug for 2.5
  plate right mug
    croissant
steam on mug
light window left
shot 4s 60mm on mug up 20 push 8%
shot 3s 85mm f2.8 on croissant close
```

A landscape:

```
ground grass lake
tree birch 12m at -6m,-14m
sun golden left
haze 80m low
shot 5s 28mm f8 from 0,150,0 to 0,150,-40 on 0,300,-30m
```

Land from the air:

```
ground snow mountains bare
sun sunrise left
sky clear
shot 6s 28mm f8 from 0,900m,2km to 0,1km,1km on 0,700m,-4km
```

A greeting with music and a title:

```
look kodak
music piano warm
def cake r=11 h=7 : cream
  cyl r h
  ring 7 radius r-3 candle pink r .35 h 6 at 0,h,0
den
  plate r 15
    cake
title "HAPPY BIRTHDAY, MAYA!" low 1..5s
shot 6s 50mm f2.8 on cake fill 50% shift 0,.1
```
