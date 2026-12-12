//! Scenes: rooms that play together at set volumes, saved under a name
//! and set again in one click. The first room leads the group.

use crate::engine::{Command, Group};

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    /// Each room's UUID and volume, the leading room first.
    pub rooms: Vec<(String, u8)>,
}

impl Scene {
    /// The group as it is now: its rooms and their volumes.
    pub fn of(name: &str, group: &Group) -> Self {
        Self {
            name: name.trim().to_string(),
            rooms: group
                .rooms
                .iter()
                .map(|r| (r.uuid.clone(), r.volume))
                .collect(),
        }
    }

    /// "Salon 25 · Cuisine 18", with the rooms the house still has.
    pub fn summary(&self, groups: &[Group]) -> String {
        self.rooms
            .iter()
            .filter_map(|(uuid, volume)| {
                let room = groups
                    .iter()
                    .flat_map(|g| &g.rooms)
                    .find(|r| r.uuid == *uuid)?;
                Some(format!("{} {volume}", room.name))
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The first available room leads the scene. Regroup before setting volumes.
    pub fn commands(&self, groups: &[Group]) -> Option<(String, Vec<Command>)> {
        let rooms: Vec<&(String, u8)> = self
            .rooms
            .iter()
            .filter(|(uuid, _)| {
                groups
                    .iter()
                    .flat_map(|g| &g.rooms)
                    .any(|r| r.uuid == *uuid)
            })
            .collect();
        let (lead, _) = *rooms.first()?;
        let in_scene = |uuid: &str| rooms.iter().any(|(u, _)| u == uuid);
        let mut commands = Vec::new();
        let mut together: Vec<&str> = vec![lead];
        match groups
            .iter()
            .find(|g| g.rooms.iter().any(|r| r.uuid == *lead))
        {
            Some(group) if group.id == *lead => {
                for room in &group.rooms[1..] {
                    if in_scene(&room.uuid) {
                        together.push(&room.uuid);
                    } else {
                        commands.push(Command::Leave(room.uuid.clone()));
                    }
                }
            }
            _ => commands.push(Command::Leave(lead.clone())),
        }
        for (uuid, _) in &rooms[1..] {
            if !together.contains(&uuid.as_str()) {
                commands.push(Command::Join(uuid.clone(), lead.clone()));
            }
        }
        for (uuid, volume) in rooms {
            commands.push(Command::Volume(uuid.clone(), *volume));
        }
        Some((lead.clone(), commands))
    }
}

const FILE: &str = "scenes.tsv";

pub fn load() -> Vec<Scene> {
    crate::library::data_file(FILE)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

pub fn save(scenes: &[Scene]) {
    let Some(path) = crate::library::data_file(FILE) else {
        return;
    };
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Err(error) = std::fs::write(&path, format(scenes)) {
        log::warn!("scènes non enregistrées : {error}");
    }
}

/// One scene a line: its name, then `uuid:volume` for each room, by tabs.
fn format(scenes: &[Scene]) -> String {
    scenes
        .iter()
        .map(|scene| {
            let name = scene.name.replace(['\t', '\n', '\r'], " ");
            let rooms = scene
                .rooms
                .iter()
                .map(|(uuid, volume)| format!("{uuid}:{volume}"));
            std::iter::once(name)
                .chain(rooms)
                .collect::<Vec<_>>()
                .join("\t")
                + "\n"
        })
        .collect()
}

fn parse(text: &str) -> Vec<Scene> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.trim().to_string();
            let rooms: Vec<(String, u8)> = fields
                .filter_map(|field| {
                    let (uuid, volume) = field.rsplit_once(':')?;
                    Some((uuid.to_string(), volume.parse().ok()?))
                })
                .collect();
            (!name.is_empty() && !rooms.is_empty()).then_some(Scene { name, rooms })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Room;

    fn room(uuid: &str) -> Room {
        Room {
            uuid: uuid.into(),
            name: uuid.to_uppercase(),
            ip: String::new(),
            speakers: 1,
            models: Vec::new(),
            volume: 10,
            mute: false,
            battery: None,
            sub: false,
            surrounds: false,
        }
    }

    fn group(uuids: &[&str]) -> Group {
        let mut group = Group::alone(room(uuids[0]));
        group.rooms.extend(uuids[1..].iter().map(|u| room(u)));
        group
    }

    fn scene(rooms: &[(&str, u8)]) -> Scene {
        Scene {
            name: "Soirée".into(),
            rooms: rooms.iter().map(|(u, v)| ((*u).to_string(), *v)).collect(),
        }
    }

    fn said(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .map(|c| match c {
                Command::Leave(u) => format!("leave {u}"),
                Command::Join(u, to) => format!("join {u} {to}"),
                Command::Volume(u, v) => format!("vol {u} {v}"),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_scene_regroups_the_house_and_sets_each_volume() {
        // a leads b and c; d plays alone. The scene wants a with d.
        let groups = [group(&["a", "b", "c"]), group(&["d"])];
        let (lead, commands) = scene(&[("a", 25), ("d", 18), ("c", 12)])
            .commands(&groups)
            .unwrap();
        assert_eq!(lead, "a");
        assert_eq!(
            said(&commands),
            ["leave b", "join d a", "vol a 25", "vol d 18", "vol c 12"]
        );
    }

    #[test]
    fn a_leading_room_inside_another_group_leaves_it_first() {
        let groups = [group(&["a", "b"])];
        let (lead, commands) = scene(&[("b", 20), ("a", 30)]).commands(&groups).unwrap();
        assert_eq!(lead, "b");
        assert_eq!(
            said(&commands),
            ["leave b", "join a b", "vol b 20", "vol a 30"]
        );
    }

    #[test]
    fn rooms_gone_from_the_house_are_skipped() {
        let groups = [group(&["a"])];
        let (lead, commands) = scene(&[("x", 5), ("a", 9)]).commands(&groups).unwrap();
        assert_eq!(lead, "a");
        assert_eq!(said(&commands), ["vol a 9"]);
        assert!(scene(&[("x", 5)]).commands(&groups).is_none());
    }

    #[test]
    fn the_selected_room_leads_the_remaining_scene_in_saved_order() {
        let groups = [group(&["a"]), group(&["b"]), group(&["c"])];
        let (lead, commands) = scene(&[("x", 5), ("c", 30), ("b", 20)])
            .commands(&groups)
            .unwrap();
        assert_eq!(lead, "c");
        assert_eq!(said(&commands), ["join b c", "vol c 30", "vol b 20"]);
    }

    #[test]
    fn scenes_round_trip_through_their_file() {
        let scenes = vec![
            scene(&[("RINCON_A", 25), ("RINCON_B", 0)]),
            Scene {
                name: "Matin\tcalme".into(),
                rooms: vec![("RINCON_C".into(), 100)],
            },
        ];
        let read = parse(&format(&scenes));
        assert_eq!(read[0], scenes[0]);
        assert_eq!(read[1].name, "Matin calme");
        assert_eq!(parse("sans pièce\n\nnom\tRINCON_A:abc\n"), Vec::new());
    }
}
