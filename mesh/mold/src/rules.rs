/* BLOCK_HEADER_BEGIN =======================================================================
File    : rules.rs
Updated : 2026-12-31

# Description
The sheet of rules: how each named point is found, and what it does when others are moved. All that
is known about what a mesh stands for is in there, not in the program.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashSet;

// A direction, by how much of it goes to the front, up and away from the middle.
pub(crate) type Way = [f64; 3];

// How a point is found near the place that was picked for it, or from other points.
#[derive(Clone)]
pub(crate) enum Rule {
    // Furthest out that way.
    Far(Way),
    // Where the outline bulges, seen from the line between two points.
    Bump(String, String),
    // Deepest under the line between two points.
    Hollow(String, String),
    // As far to the side as the first, as high as the second.
    Cross(String, String),
    // Where the surface ends at the side, as high as the point. Gaps up to that wide do not count.
    Outline(String, f64),
    // Out from the middle of the shape, by degrees from the front to the side and up, where the
    // surface ends.
    Ray(String, [f64; 2]),
    // Just where it was picked.
    Here,
    // Where it was picked, or right beside that on the edge of what stands before it.
    Edge,
}

impl Rule {
    // Whether the point has to be picked in a picture. The others are found from these.
    pub(crate) fn is_picked(&self) -> bool {
        matches!(
            self,
            Rule::Far(_) | Rule::Bump(..) | Rule::Here | Rule::Edge
        )
    }
}

pub(crate) struct Point {
    pub(crate) name: String,
    pub(crate) rule: Rule,
    // Whether it is searched for on the outline in the middle.
    pub(crate) on_line: bool,
}

// A place inside of the shape: as high as these points on average, and as far to the front as
// those; without those, halfway from where the shape begins at that height to where it ends.
pub(crate) struct Center {
    pub(crate) name: String,
    pub(crate) up: Vec<String>,
    pub(crate) front: Vec<String>,
}

// How a line on the surface is found.
pub(crate) enum Course {
    // Around the opening of that name, along its edge.
    Inner(String),
    // The same, where the surface that begins at the edge first bends.
    Outer(String),
    // Beside the groove or gap between two lines, on the side of the first.
    Edge(String, String),
    // Through the places that were picked for it.
    Here,
}

pub(crate) struct Curve {
    pub(crate) name: String,
    pub(crate) course: Course,
}

// Rows of points beside lines, which are put where the surface bends.
pub(crate) struct Rows {
    pub(crate) name: String,
    pub(crate) from: Vec<String>,
    pub(crate) count: usize,
    // How many of them, from the line on, are kept as a selection.
    pub(crate) keep: usize,
}

// The edge around an opening, seen from one side.
pub(crate) struct Rim {
    pub(crate) name: String,
    // The end nearest to the middle, the one furthest from it, the highest and the lowest.
    pub(crate) ends: [String; 4],
    pub(crate) seen: Way,
}

impl Rim {
    // Its own name and those of its ends.
    pub(crate) fn names(&self) -> Vec<&String> {
        [&self.name].into_iter().chain(&self.ends).collect()
    }
}

// What a point does when others are moved. One without a line stays.
pub(crate) enum Follow {
    Between(String, String),
    With(String),
}

// A part that keeps its form and goes along with a point or a rim.
pub(crate) struct Whole {
    pub(crate) name: String,
    pub(crate) with: String,
    // The points it lies between, seen from the front. Without any it is the selection of its name.
    pub(crate) span: Vec<String>,
}

// Points measured along the line between two others.
pub(crate) struct Ratio {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) points: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Rules {
    // The two points that are one unit apart.
    pub(crate) unit: [String; 2],
    // Whether there is a line in the middle, with the same things on both sides of it.
    pub(crate) middle: bool,
    pub(crate) points: Vec<Point>,
    pub(crate) rims: Vec<Rim>,
    pub(crate) follows: Vec<(String, Follow)>,
    pub(crate) wholes: Vec<Whole>,
    pub(crate) centers: Vec<Center>,
    pub(crate) curves: Vec<Curve>,
    // Parts that are fitted as they are, each with the points around it.
    pub(crate) lumps: Vec<(String, Vec<String>)>,
    pub(crate) rows: Vec<Rows>,
    pub(crate) ratios: Vec<Ratio>,
}

// Units: how wide a gap in the surface may be without being its end.
const GAP: f64 = 0.45;

// "front", "front,down" and so on.
pub(crate) fn way(text: &str) -> Result<Way, String> {
    let mut out = [0.0; 3];
    for word in text.split(',') {
        let (axis, sign) = match word {
            "front" => (0, 1.0),
            "back" => (0, -1.0),
            "up" => (1, 1.0),
            "down" => (1, -1.0),
            "out" => (2, 1.0),
            "in" => (2, -1.0),
            _ => {
                return Err(format!(
                    "'{word}' is no direction; there are front, back, up, down, out and in"
                ));
            }
        };
        out[axis] += sign;
    }
    let long = out.iter().map(|x| x * x).sum::<f64>().sqrt();
    if long == 0.0 {
        return Err(format!("'{text}' goes nowhere"));
    }
    Ok(out.map(|x| x / long))
}

impl Rules {
    pub(crate) fn read(text: &str) -> Result<Rules, String> {
        let mut rules = Rules::default();
        let mut on_line = false;
        for (number, line) in text.lines().enumerate() {
            let words: Vec<&str> = line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect();
            if !words.is_empty() {
                let told = |why: String| {
                    format!(
                        "line {} of the rules, '{}': {why}",
                        number + 1,
                        words.join(" ")
                    )
                };
                rules.take(&words, &mut on_line).map_err(told)?;
            }
        }
        rules.sound()?;
        Ok(rules)
    }

    fn take(&mut self, words: &[&str], on_line: &mut bool) -> Result<(), String> {
        let own = |word: &str| word.to_string();
        let all = |words: &[&str]| words.iter().map(|word| own(word)).collect::<Vec<_>>();
        let number = |word: &str| word.parse::<f64>().ok().filter(|number| number.is_finite());
        match *words {
            ["unit", a, b]
            | ["ratio", a, b, ..]
            | ["point", _, "bump" | "hollow", a, b]
            | ["curve", _, "edge", a, b]
            | ["follow", _, "between", a, b]
                if a == b =>
            {
                return Err(format!(
                    "this goes from one to another, but {a} is named for both"
                ));
            }
            ["unit", a, b] => self.unit = [own(a), own(b)],
            ["line", "middle"] => (*on_line, self.middle) = (true, true),
            ["line", "none"] => *on_line = false,
            ["point", name, ref rule @ ..] => {
                let rule = match *rule {
                    ["far", to] => Rule::Far(way(to)?),
                    ["bump", a, b] => Rule::Bump(own(a), own(b)),
                    ["hollow", a, b] => Rule::Hollow(own(a), own(b)),
                    ["cross", a, b] => Rule::Cross(own(a), own(b)),
                    ["outline", a] => Rule::Outline(own(a), GAP),
                    ["outline", a, "gap", wide] => {
                        let wide = number(wide).filter(|wide| *wide >= 0.0);
                        Rule::Outline(own(a), wide.ok_or("the gap is a number of units")?)
                    }
                    ["ray", center, degrees] => {
                        let degrees: Option<Vec<f64>> = degrees.split(',').map(number).collect();
                        let degrees = degrees.and_then(|degrees| degrees.try_into().ok());
                        let why = "a ray goes by two numbers of degrees: <to the side>,<up>";
                        Rule::Ray(own(center), degrees.ok_or(why)?)
                    }
                    ["here"] => Rule::Here,
                    ["edge"] => Rule::Edge,
                    _ => {
                        return Err("a point is found by one of: far <way>, bump <a> <b>, hollow <a> <b>, \
                                    cross <a> <b>, outline <a> [gap <n>], ray <center> <side>,<up>, here, edge"
                            .into());
                    }
                };
                let needs_line = matches!(rule, Rule::Bump(..) | Rule::Hollow(..));
                if needs_line && !*on_line {
                    return Err(
                        "bump and hollow are searched for on a line; put 'line middle' before"
                            .into(),
                    );
                }
                let on_line = needs_line || *on_line && matches!(rule, Rule::Far(_));
                self.points.push(Point {
                    name: own(name),
                    rule,
                    on_line,
                });
            }
            ["center", name, "up", ref rest @ ..] if !rest.is_empty() => {
                let (up, front) = match rest.iter().position(|word| *word == "front") {
                    Some(at) => (&rest[..at], &rest[at + 1..]),
                    None => (rest, &rest[..0]),
                };
                if up.is_empty() || front.is_empty() && up.len() < rest.len() {
                    return Err("a center lies by: up <points> [front <points>]".into());
                }
                self.centers.push(Center {
                    name: own(name),
                    up: all(up),
                    front: all(front),
                });
            }
            ["curve", name, ref rule @ ..] => {
                let course =
                    match *rule {
                        ["rim", rim, "inner"] => Course::Inner(own(rim)),
                        ["rim", rim, "outer"] => Course::Outer(own(rim)),
                        ["edge", a, b] => Course::Edge(own(a), own(b)),
                        ["here"] => Course::Here,
                        _ => return Err(
                            "a curve is found by one of: rim <rim> inner|outer, edge <a> <b>, here"
                                .into(),
                        ),
                    };
                self.curves.push(Curve {
                    name: own(name),
                    course,
                });
            }
            ["rows", name, "from", ref rest @ ..] => {
                let (rest, keep) = match *rest {
                    [ref rest @ .., "keep", keep] => (rest, keep.parse().ok()),
                    _ => (rest, Some(0)),
                };
                let (count, from) = rest
                    .split_last()
                    .ok_or("rows are given by: from <curves> <count> [keep <n>]")?;
                let count = count
                    .parse::<usize>()
                    .ok()
                    .filter(|count| (1..=8).contains(count));
                let (Some(count), Some(keep)) = (count, keep.filter(|_| !from.is_empty())) else {
                    return Err(
                        "rows are given by: from <curves> <count from 1 to 8> [keep <n>]".into(),
                    );
                };
                if keep > count {
                    return Err("no more rows can be kept than there are".into());
                }
                self.rows.push(Rows {
                    name: own(name),
                    from: all(from),
                    count,
                    keep,
                });
            }
            ["rim", name, a, b, c, d, ref rest @ ..] => {
                let seen = match *rest {
                    [] => way("front")?,
                    ["seen", from] => way(from)?,
                    _ => return Err("after the four ends there can be: seen <way>".into()),
                };
                self.rims.push(Rim {
                    name: own(name),
                    ends: [a, b, c, d].map(own),
                    seen,
                });
            }
            ["follow", name, "between", a, b] => self
                .follows
                .push((own(name), Follow::Between(own(a), own(b)))),
            ["follow", name, "with", a] => self.follows.push((own(name), Follow::With(own(a)))),
            ["whole", name, "with", with] => {
                self.wholes.push(Whole {
                    name: own(name),
                    with: own(with),
                    span: Vec::new(),
                });
            }
            ["whole", name, "with", with, "between", ref span @ ..] if span.len() > 1 => {
                self.wholes.push(Whole {
                    name: own(name),
                    with: own(with),
                    span: all(span),
                });
            }
            ["whole", name, "fit", ref points @ ..] => {
                if points.len() < 4 {
                    return Err(
                        "to fit a part as it is takes at least four points around it".into(),
                    );
                }
                self.lumps.push((own(name), all(points)));
            }
            ["ratio", a, b, ":", ref points @ ..] if !points.is_empty() => {
                self.ratios.push(Ratio {
                    from: own(a),
                    to: own(b),
                    points: all(points),
                });
            }
            _ => return Err("this is no rule; see references/mesh-mold.md".into()),
        }
        Ok(())
    }

    // Refuses names that are there twice or that nothing is found by, and points that wait for each
    // other.
    fn sound(&self) -> Result<(), String> {
        let mut known = HashSet::new();
        for name in self
            .names()
            .chain(self.rims.iter().map(|rim| rim.name.as_str()))
        {
            if !known.insert(name) {
                return Err(format!("the rules have {name} twice"));
            }
        }
        // Lines, places inside and parts are no points, so only the rules made for them may name
        // them.
        let mut others = known.clone();
        let parts = self
            .wholes
            .iter()
            .map(|whole| &whole.name)
            .chain(self.lumps.iter().map(|lump| &lump.0));
        let parts = parts.chain(self.rows.iter().map(|rows| &rows.name));
        let lines = self.curves.iter().map(|curve| &curve.name);
        for name in self
            .centers
            .iter()
            .map(|center| &center.name)
            .chain(lines)
            .chain(parts)
        {
            if !others.insert(name) {
                return Err(format!("the rules have {name} twice"));
            }
        }
        let mut before = HashSet::new();
        for Curve { name, course } in &self.curves {
            match course {
                Course::Inner(rim) | Course::Outer(rim)
                    if !self.rims.iter().any(|other| other.name == *rim) =>
                {
                    return Err(format!(
                        "the rules have {name} go around {rim}, which is no rim"
                    ));
                }
                Course::Edge(a, b) => {
                    if let Some(lacking) = [a, b].into_iter().find(|on| !before.contains(*on)) {
                        return Err(
                            match self.curves.iter().any(|curve| curve.name == *lacking) {
                                true => format!(
                                    "the rules find {name} from the curve {lacking}, which has to come first"
                                ),
                                false => format!(
                                    "the rules find {name} from {lacking}, but have no such curve"
                                ),
                            },
                        );
                    }
                }
                _ => {}
            }
            before.insert(name);
        }
        for Rows { name, from, .. } in &self.rows {
            if let Some(lacking) = from.iter().find(|on| !before.contains(on)) {
                return Err(format!(
                    "the rules put the rows {name} beside {lacking}, which is no curve"
                ));
            }
        }
        for point in &self.points {
            if let Rule::Ray(center, _) = &point.rule
                && self.center(center).is_none()
            {
                return Err(format!(
                    "the rules find {} from {center}, which is no center",
                    point.name
                ));
            }
        }
        if self.unit[0].is_empty() {
            return Err("the rules have no unit; add 'unit <a> <b>' with two points as far apart as one unit".into());
        }
        let follows = self.follows.iter().flat_map(|(name, follow)| match follow {
            Follow::Between(a, b) => vec![name, a, b],
            Follow::With(a) => vec![name, a],
        });
        let ratios = self
            .ratios
            .iter()
            .flat_map(|ratio| [&ratio.from, &ratio.to].into_iter().chain(&ratio.points));
        let wholes = self
            .wholes
            .iter()
            .flat_map(|whole| std::iter::once(&whole.with).chain(&whole.span));
        let points = self.points.iter().flat_map(|point| self.needs(&point.rule));
        let lumps = self.lumps.iter().flat_map(|lump| &lump.1);
        for name in self
            .unit
            .iter()
            .chain(follows)
            .chain(ratios)
            .chain(wholes)
            .chain(points)
            .chain(lumps)
        {
            if !known.contains(name.as_str()) {
                return Err(format!(
                    "the rules name {name}, but do not say how it is found"
                ));
            }
        }
        let picked = |name: &String| {
            self.points
                .iter()
                .any(|point| point.name == *name && point.rule.is_picked())
        };
        if let Some(name) = self.unit.iter().find(|name| !picked(name)) {
            return Err(format!(
                "the rules measure by {name}, but a unit goes between two points that are picked"
            ));
        }
        if let Some(name) = self.unit.iter().find(|name| self.on_edge(name)) {
            let instead = "but edges are searched for in units; use here instead of edge";
            return Err(format!("the rules measure by {name}, {instead}"));
        }
        if let Some((name, _)) = self
            .follows
            .iter()
            .find(|(name, _)| self.rim_of(name).is_some())
        {
            return Err(format!(
                "the rules have {name} follow another, but a rim only moves when it is told to"
            ));
        }
        self.order().map(drop)?;
        let next = |name: &str| {
            self.follow(name).map(|follow| match follow {
                Follow::Between(a, b) => vec![a.as_str(), b],
                Follow::With(a) => vec![a.as_str()],
            })
        };
        for (name, _) in &self.follows {
            let mut todo = next(name).unwrap_or_default();
            let mut seen = HashSet::new();
            while let Some(on) = todo.pop() {
                if on == name {
                    return Err(format!("the rules make {name} follow itself"));
                }
                if seen.insert(on) {
                    todo.extend(next(on).unwrap_or_default());
                }
            }
        }
        Ok(())
    }

    // All points, those at the ends of rims too.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        let ends = self.rims.iter().flat_map(|rim| &rim.ends);
        self.points
            .iter()
            .map(|point| &point.name)
            .chain(ends)
            .map(String::as_str)
    }

    // The points that have to be picked in a picture; the others are found from them.
    pub(crate) fn picked(&self) -> impl Iterator<Item = &str> {
        let picked = |point: &&Point| point.rule.is_picked();
        let ends = self.rims.iter().flat_map(|rim| &rim.ends);
        let lines = self
            .curves
            .iter()
            .filter(|curve| matches!(curve.course, Course::Here))
            .map(|curve| &curve.name);
        self.points
            .iter()
            .filter(picked)
            .map(|point| &point.name)
            .chain(ends)
            .chain(lines)
            .map(String::as_str)
    }

    // Whether the point is on the edge of something.
    pub(crate) fn on_edge(&self, name: &str) -> bool {
        self.points
            .iter()
            .any(|point| point.name == name && matches!(point.rule, Rule::Edge))
    }

    pub(crate) fn curve(&self, name: &str) -> Option<&Curve> {
        self.curves.iter().find(|curve| curve.name == name)
    }

    pub(crate) fn center(&self, name: &str) -> Option<&Center> {
        self.centers.iter().find(|center| center.name == name)
    }

    // The points that one found by this rule starts from.
    pub(crate) fn needs<'a>(&'a self, rule: &'a Rule) -> Vec<&'a String> {
        match rule {
            Rule::Bump(a, b) | Rule::Hollow(a, b) | Rule::Cross(a, b) => vec![a, b],
            Rule::Outline(a, _) => vec![a],
            Rule::Ray(center, _) => self.center(center).map_or(Vec::new(), |center| {
                center.up.iter().chain(&center.front).collect()
            }),
            Rule::Far(_) | Rule::Here | Rule::Edge => Vec::new(),
        }
    }

    pub(crate) fn follow(&self, name: &str) -> Option<&Follow> {
        self.follows
            .iter()
            .rfind(|follow| follow.0 == name)
            .map(|follow| &follow.1)
    }

    // The rim of that name, or the one that has it as an end.
    pub(crate) fn rim_of(&self, name: &str) -> Option<&Rim> {
        self.rims
            .iter()
            .find(|rim| rim.name == name || rim.ends.iter().any(|end| end == name))
    }

    // The points so that each comes after those that it is found from.
    pub(crate) fn order(&self) -> Result<Vec<&Point>, String> {
        let of_rims = |name: &String| self.rim_of(name).is_some();
        let mut out: Vec<&Point> = Vec::new();
        let mut rest: Vec<&Point> = self.points.iter().collect();
        while !rest.is_empty() {
            let ready = |point: &&Point| {
                let there =
                    |need: &String| of_rims(need) || out.iter().any(|point| point.name == *need);
                self.needs(&point.rule).into_iter().all(there)
            };
            let (now, later): (Vec<&Point>, Vec<&Point>) = rest.into_iter().partition(ready);
            if now.is_empty() {
                return Err(format!("the rules find {} from itself", later[0].name));
            }
            out.extend(now);
            rest = later;
        }
        Ok(out)
    }
}
