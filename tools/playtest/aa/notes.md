# Playing AA

What a player knows going in. The rules behind each point are in `docs/spec`, which
`tools/spec.py find WORDS` searches.

## The screen

- `look` lists what's yours (`mine`), others' things in sight (`seen`), and buildings the fog
  shows as last seen (`known`), each with its id and place in metres. Click things by id.
  Among them are `marker`s, what the minimap marks with nothing on the map to click, such as
  where an objective wants you: give one's id as a place to go.
- What the screen says (messages, subtitles, objectives) comes in `heard`. Tutorials and
  missions say what they want there, and often wait for you to press what they name, such as
  the message log's button (`panel.messages`).
- Each of yours lists the orders it can be given in `orders`, in the words the orders take
  (an `action` for `order`, a template for `recruit`), and in `cannot`, why the rest can't be
  given now. `explain` a button, such as `action.recruit.<template>`, to read its tooltip:
  name, cost, upkeep and what it's for.
- While a panel such as the message log is up, the map takes no clicks: close it
  (`panel.close`) once you've read it.
- A click on a thing is refused as `out_of_sight` where the fog hides it. With an order
  waiting for its target, a click on the minimap gives it there instead.
- A mission can hand you things it placed: until it does, they show as neutral, but can still be
  selected.
- Missions also give timed prompts, such as to retreat before a regiment routs. A turn stops
  for what's said, so play on without `until` while one may come.

## Orders

- A button that asks for a place next, such as UNPACK, says so in `tip`: `order` with a target
  presses it and clicks there in one go.
- A special operation goes on what it's clicked on if it works on that, else on the ground
  there.

## Money and supply

- Only money is stockpiled. Ammo and oil are rates: production either covers upkeep or it
  doesn't, and a shortfall costs money. What you recruit or research is paid in full up front.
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

## Taking a city

- A city goes to whoever has weight in its centre's zone while its owner has none there. Weight
  is armed things, by their strength and health: armed buildings count, planes don't.
- A city is contested while its owner's side doesn't outweigh its enemies there.
- A capturable building brought to no health by an attack changes hands instead of falling.
