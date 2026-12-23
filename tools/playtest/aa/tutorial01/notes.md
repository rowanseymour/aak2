# Playing tutorial01

- First the tutorial asks you to open the message log: play the match on with an empty `command`, then `press` `panel.messages` to open it. `press` `panel.close` before giving orders, as it covers the map.
- Early on the tutorial asks you to move the pointer to the screen's left edge and waits there; pointing the `camera` somewhere else, such as [120, 212], satisfies it. The regiment takes no orders until the MOVE step starts just after.
- First fight: `kill` the German recon regiment 2092. When the tutorial asks for RUN, `do` `retreat` `at` [214, 186], behind the reinforcements, which finish off the second German regiment without orders.
- Objective 2 completes once a regiment reaches the Corps HQ: move both to [156, 111], where its marker is.
- After objective 2 the tutorial waits for you to `select` the Corps HQ 1220.
- The Corps HQ 1220 is neutral, with no orders, until the tutorial hands it over and asks for DEPLOY.
- At the Corps HQ, the Infantry Division HQ is recruited as `regiment-rus-hq-infantry` and the ammo depot as `rus-truck-ammo`.
- To unpack a truck, `do` `unpack` `at` clear ground away from buildings, such as [150, 128] for the Infantry Division HQ and [138, 112] for the ammo depot; a spot beside a building isn't taken.
- A recruited truck's id is in the "recruited" message's `about`.
- Objective 6 (attach): `do` `hq-attach` with the damaged regiment 3868, with no `at`; it attaches at once, wherever the regiment is.
- After the attach, the tutorial teaches formations: give the regiment a `formation` other than the one it's in. The data's ids aren't the screen's names: `regiment-aggressive` is Assault, `regiment-defensive` is Aggressive.
- Objective 7: the stranded regiment 2146 can't be clicked until "trapped behind enemy lines" brings it into sight. Then call in `special` `rus-supply-drop-tutorial` `at` 2146. The match is won a little after the crate lands, with nothing more to do.
