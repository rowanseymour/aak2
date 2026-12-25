# Playing AA

What a player knows going in. The rules behind each point are in `docs/spec`, which
`tools/spec.py find WORDS` searches.

A point in a map's notes marked *Guide* is from a player's guide to the original, and one marked
*Player* from someone who knows the original well: no run has borne either out. Go by the screen
where they differ, and note what you saw.

## The screen

- A `survey` lists what's yours (`mine`), others' things in sight (`seen`), and buildings the fog
  shows as last seen (`known`), each with its id and place in metres. Click things by id.
  Among them are `marker`s, what the minimap marks with nothing on the map to click, such as
  where an objective wants you: give one's id as a place to go.
- What the screen says (messages, subtitles, objectives) comes in `heard`. Tutorials and
  missions say what they want there, and often wait for you to do what they name.
- Each of yours says how it stands, such as what it's `doing` and the `hq` it's attached to.
  A share, such as `morale`, is from 0 to 1, and what doesn't apply is left out: a regiment is in
  supply unless it says `out_of_supply`.
- Each of yours lists the orders it can be given in `orders`: an `action` is a `do` of its
  own, such as `unpack`; a `recruit` template is the `what` of `do` `recruit`, and a `build` one
  of `do` `build`. `cannot` says why the rest can't be given now. `explain` an order, such as
  `{"things": [1220], "do": "recruit", "what": "rus-truck-ammo"}`, to read its tooltip: name,
  cost, upkeep and what it's for.
- An order on a thing the fog hides is refused as `out_of_sight`.
- A mission can hand you things it placed: until it does, they show as neutral, but can still be
  selected.
- Missions also give timed prompts, such as to retreat before a regiment routs. Keep
  waits short while one may come.

## Orders

- An order that takes a place, such as `unpack`, takes it as `at`.
- A selection holds at most six things, so give a bigger force its orders in groups of six.
- `hq-attach` takes no `at`, since the game picks the HQ, and goes to one regiment at a time.
- An engaged regiment in an aggressive formation fights on before it follows a move. To get it out
  of a fight, put it in column first, then move it.
- A special operation, from a survey's `special`, goes on what its `at` names if it works on
  that, else on the ground there.
- A special operation's cost is in experience, not money.

## Money and supply

- Only money is stockpiled. Ammo and oil are rates: production either covers upkeep or it
  doesn't, and a shortfall costs money. What you recruit or research is paid in full up front.
- Money piling up does nothing: spend it on regiments, and on the HQs and buildings that allow
  more and better ones.
- A regiment fights well only in supply: attached to a Division HQ, standing in a supply zone
  of its side or an ally's, not being fought and not bombarded lately. Recruiting at a Division
  HQ attaches what it recruits there.
- Supply zones come from the Corps HQ, Division HQs, depots, city centres and airfields. Division
  HQs and depots are relays: they give supply only while linked through zones to a source, such
  as the Corps HQ or a city.

## HQs

- HQs recruit what their Deploy menu lists; what the menu offers is the tooltip's to explain.
  A Division HQ can be a truck, which drives where it's sent and unpacks there into its
  building; packed, it produces less.
- A Division HQ holds a few regiments (three to six, by kind): one that's full refuses more.

## Objectives

- Once the secondary objectives are done, or one can't be got any further, go for the main one
  rather than searching the map.

## Taking a city

- A city goes to whoever has weight in its centre's zone while its owner has none there. Weight
  is armed things, by their strength and health: armed buildings count, planes don't.
- A city is contested while its owner's side doesn't outweigh its enemies there.
- A capturable building brought to no health by an attack changes hands instead of falling.
