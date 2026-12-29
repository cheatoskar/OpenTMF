//! What `recipe_help` tells, by topic.

pub const TOPICS: [&str; 4] = ["recipe", "objects", "own", "plan"];

pub fn of(topic: &str) -> Option<&'static str> {
    Some(match topic {
        "recipe" => RECIPE,
        "objects" => OBJECTS,
        "own" => OWN,
        "plan" => PLAN,
        _ => return None,
    })
}

const RECIPE: &str = "\
RECIPE: one statement per line, `#` starts a remark.
  name <words>                     name of the track
  mood Sunrise|Day|Sunset|Night    default Day
  medals <bronze> <silver> <gold> <author>   milliseconds; prove_track can set them from the driven time
  uid <word>                       optional; without it every build gets a new one
  block <Name> <x> <y> <z> <N|E|S|W> [to <x> <y> <z>] [ground|air] [shape <n>] [bored]
                                   `to` fills a box of cells with the block. Names: search_blocks. `bored`: see topic own.
  water <x0> <z0> <x1> <z1>        paints an area with water (cells, inclusive)
  dirt  <x0> <z0> <x1> <z1>        paints an area with dirt
  hill  <x0> <z0> <x1> <z1> <n>    raises painted dirt by n steps of 2 cells
  text <mode line>                 a line of the OpenTMF mode text: portals, gates, lifts, plates, cubes ... (topic objects)
  hole, model, free, opening, tunnel   own and freely placed blocks (topic own)
  reach <m>                        how far portal shots go; without it as far as one sees
  players <n>                      how many drive together, 1 to 4
  `text` lines and own blocks make the track playable in OpenTMF only.
GRID: Stadium, cells 0..31 in x and z, 1..31 in y; a cell is 32 m x 8 m x 32 m. y 1 is the ground, y 2 the first above.
  World metres = cell * (32, 8, 32); the middle of cell (16, _, 3) is x 528, z 112.
DIRECTION: the side the front of the block looks to: N = +z, E = -x, S = -z, W = +x. A start block sends the car there.
  Blocks larger than one cell keep their lowest corner at the given cell in every direction.
  `ground` / `air` picks the variant of a block; without it: ground at y 1 off the water, else air.
  Plain roads choose straight, curve or crossing by their neighbours.
A track needs exactly one start and at least one finish (or one start/finish block with a checkpoint for laps).
Other topics: objects, own, plan.
";

const OBJECTS: &str = "\
OBJECTS: lines of the mode text, each behind the word `text` of the recipe. Positions are ground points in metres in the
world; heading in degrees, 0 = +z, 90 = +x; width is across the heading, depth along it. Channels are 0 to 63.
  needs portal machines            modes the track asks for: portal, machines, coop, items, collision, firewater, firstperson, football
PORTALS (`needs portal`: players shoot their own; a car goes through and keeps its speed, turned with the portal)
  portal on StadiumCircuit         only surfaces of these materials take portals
  portal area 528 9 200 0 32 1 8 panel   and every surface in this box: middle of its foot, heading, width, depth, height, look panel|quiet|dark
  portal on everywhere             every surface takes portals, also with areas. `portal on surfaces`: only the areas do
                                   without any such line every surface takes portals. An opening is 4.4 m x 6 m.
  portal 1 528 12 200 0 0 -1 0 1 0       a fixed portal: number, x y z, direction off the surface, up; two of each number.
                                   With fixed portals nobody can place others.
MACHINES
  plate 528 9.5 230 0 8 4 1 hold         x y z heading width depth channel hold|latch [cars]: turns the channel on
  switch 528 9.5 310 0 16 8 3 all 5 speed 200 1000 not on 2     x y z heading width depth channel all|any hold|latch|<seconds on>, conditions
  gate 528 9.5 320 0 16 6 3 slide        x y z heading width height channel [slide|roll|iris]: open while the channel is on
  gate 528 9.5 320 0 8 8 0 iris in round 0 0 opens 16 60 20 all 2 cars 1 16
                                   `in square|arch|round <pitch> <roll>`: fills an opening of this form.
                                   `opens <across> <before> <behind> <switch rule>`: opens by itself, in place of the channel
  lift 528 9.5 340 0 12 12 0 8 0 5 on 4  x y z heading width depth, way across up along, speed m/s, on <channel>
  lift 528 9.5 360 0 12 12 16 0 0 5 beat 4 6     the same by the clock: seconds there, seconds back
  jump 528 9.5 360 0 8 8 0 20 30         throws the car: x y z heading width depth, push across up along in m/s
  cube 528 9.5 380 0 24 16 3 [empty]     x y z heading width depth of the level field it slides on, its edge 2 to 4; it presses
                                   plates and goes through portals. `empty`: a field for a cube that comes through a portal
  tower 540 9.5 400 180 40 90 14 push [off 5]     x y z heading range angle strength push|slow; it aims at cars it sees
  gravity 528 9.5 420 0 32 32 20 0.3 0   x y z heading width depth height, times the usual, tilt; `all` in place of the three sizes
  conditions of rules: on <ch> | speed <min> <max> km/h | cars <min> <max> | after <s> | before <s> | beat <s on> <s off> |
                                   checkpoint <n>; each may have `not` before it, 1 to 6
CO-OP (`needs coop`): plate ... <cars> asks for so many cars.
  join 528 9.5 300 0 16 10 2             x y z heading width depth channel: on while all of them stand there
OTHERS
  itembox 528 9.5 200              items-allowed boost dart oil ...
  grid 524 9.5 139 0               start places
  ground open [moon]               no stadium around the track
check_track names every line that is wrong and why.
";

const OWN: &str = "\
OWN BLOCKS: they stand anywhere, cost no cells and are tested by the real physics. Metres and degrees.
  model <file> <x> <y> <z> [turn <yaw> <pitch> <roll>] [size <s>] [on <ground>]
                                   <file>.glb in the work folder (letters, digits, - and _; at most 16 MB and 100000 triangles).
                                   x y z is the middle of its foot. Up is +y, one unit a metre
  free <Block> <x> <y> <z> [turn ...] [size ...] [on <ground>] [ground] [shape <n>]
                                   a block of the game, freely turned and scaled; x y z is the middle of its cells at their floor
  `on`: concrete, grass, ice, metal, sand, dirt, turbo, turbo2, rubber, wood, asphalt, snow, bumper, freewheeling ..., `named` (default:
                                   by the names of the model's materials) or `scenery` (cars drive through)
OPENINGS, straight through one block
  opening <square|arch|round> <x> <y> <z> <turn> <tilt> <width> <height> <length> [gate ...]
                                   cuts the last `free` block; measured in the block itself, before it is turned and scaled,
                                   from the middle of its cells at their floor; x y z is the middle of the opening's foot
  gate slide|roll|iris front|middle|back 0 <channel> [opens <across> <before> <behind> <switch rule>]
                                   a gate as large as the opening; the 0 is its place, which follows from the word before it. For example
                                   gate iris front 0 0 opens 16 40 20 all 2 cars 1 16: open for whoever comes near
  hole <square|arch|round> <x> <y> <z> <heading> <width> <height> <length>
                                   the same in the world, through every `bored` block of the grid that it meets
TUNNELS, with bends, through all `free` and `bored` blocks on their way
  tunnel <square|arch|round> <width> <height> <round> <lead> <lead> <x> <y> <z> <turn> <tilt> <roll>  <x> ... [first gate ...] [last gate ...]
                                   2 to 8 places in the world: the middle of the foot and where it leads there. round 0.2 to 2 is
                                   how far bends reach, 1 as round as a circle; the leads go straight on before and behind (m).
                                   Its walls are built between the blocks as well. Blocks of the grid are not cut: make them `free`
A block the grid would put into cell (x, y, z) stands at x*32+16, y*8, z*32+16 when it is one cell large.
";

const PLAN: &str = "\
PLAN for drive_track and prove_track: one step per line, coordinates in metres. A step lasts at most 20 s, or `for <s>`.
  to <x> <z> [speed <m/s>] [within <m>] [for <s>]   steer to a point; full throttle without speed
  wait <s> | gas 0|1 | brake 0|1 | steer <-1..1>     by hand; steer -1 is left
  stop                             brake until the car stands
  land                             until all four wheels touch the ground
  shoot 1|2 <x> <y> <z>            first or second portal, from the driver's seat towards that point;
                                   gates, lifts, cubes and towers in between stop a shot
  aim 1|2 <x> <y> <z> [for <s>]    the same as soon as no gate, lift or cube is in the way
  through <x> <z> [speed <m/s>] [for <s>]   steer to a point until the car comes out of a portal
  fall [<height>]                  straight on over the edge until the car is that low, then the respawn key; it has to stand
                                   at the last checkpoint again
  respawn                          the key alone
  item                             the item button
TWO CARS: `car 1` and `car 2` before the steps of each. `say <word>` and `await <word> [for <s>]` let them wait for each other.
FALLS (prove_track): a plan that falls or respawns after the start and after every checkpoint and still gets to the finish.
CHEATS (prove_track): plans separated by empty lines, each a way around the idea of the track. What stands before the line `try`
  is driven as usual; from there on no car may reach the next checkpoint or the finish.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_topic_says_something() {
        assert!(TOPICS.iter().all(|t| of(t).is_some_and(|h| h.len() > 500)) && of("other").is_none());
    }

    /// The examples are lines the game reads.
    #[test]
    fn the_examples_are_right() {
        let starts = ["portal on", "portal area", "plate 528", "switch 528", "gate 528", "lift 528", "join 528", "jump 528", "itembox 528", "grid 524", "gravity 528", "cube 528", "tower 540", "ground open"];
        let mut seen = 0;
        for l in OBJECTS.lines().map(str::trim) {
            let Some(from) = starts.iter().find_map(|s| l.find(s)) else { continue };
            // The example ends where the explanation begins.
            let line = l[from..].split("  ").next().unwrap().split(['[', '|', ';', ',', ':']).next().unwrap().trim();
            let line = line.strip_suffix(" panel").map_or(line.to_string(), |l| format!("{l} panel"));
            tmf_modes::objects::Course::parse(&format!("opentmf-mode 2\n{line}\n")).unwrap_or_else(|e| panic!("{line}: {e}"));
            seen += 1;
        }
        assert!(seen >= starts.len(), "{seen}");
    }
}
