use std::time::Duration;

use homereel::player::queue::{Back, Entry, Queue, QueueItem, Repeat};

fn entry(n: i64) -> Entry {
    Entry {
        id: 0,
        item: QueueItem::Library(n),
        name: format!("{n}"),
        length: 0,
        available: true,
        place: None,
        added: false,
    }
}

/// An entry in the folder `folder`, on drive 1.
fn entry_in(folder: &str, n: i64) -> Entry {
    Entry {
        place: Some((1, format!("{folder}\\{n}.mp4"))),
        ..entry(n)
    }
}

#[test]
fn random_leaves_out_folders_until_it_is_off() {
    let list = || -> Vec<Entry> {
        let folder = |n| ["v", "v\\Sub", "v\\Sub\\deep", "v\\Subway"][n as usize % 4];
        (0..20).map(|n| entry_in(folder(n), n)).collect()
    };
    let mut q = Queue::default();
    q.set_left_out(vec![(1, "V\\sub".into())]);
    q.set_random(list());
    let kept = |n: &String| matches!(n.parse::<i64>().unwrap() % 4, 0 | 3);
    assert_eq!(names(&q).len(), 10);
    assert!(names(&q).iter().all(kept));
    q.set_shuffled(false);
    let wanted: Vec<String> = (0..20).map(|n| n.to_string()).collect();
    assert_eq!(names(&q), wanted);

    // The one that plays stays, even from such a folder.
    q.set(list(), 1);
    q.set_shuffled(true);
    assert_eq!(names(&q)[0], "1");
    assert_eq!(names(&q).len(), 11);
    q.set_left_out(Vec::new());
    assert_eq!(names(&q).len(), 20);
    assert_eq!(q.current().unwrap().name, "1");
}

#[test]
fn a_left_out_folder_can_still_be_played_at_random() {
    let mut q = Queue::default();
    q.set_left_out(vec![(1, "v".into())]);
    q.set_random((0..5).map(|n| entry_in("v", n)).collect());
    assert_eq!(q.entries().len(), 5);
    // The same path on another drive is another folder.
    q.set_left_out(vec![(2, "v".into())]);
    q.set_random((0..5).map(|n| entry_in("v", n)).collect());
    assert_eq!(q.entries().len(), 5);
}

fn queue(count: i64, start: usize) -> Queue {
    let mut queue = Queue::default();
    queue.set((0..count).map(entry).collect(), start);
    queue
}

fn names(queue: &Queue) -> Vec<String> {
    queue.entries().iter().map(|e| e.name.clone()).collect()
}

fn name(queue: &Queue, id: Option<u64>) -> Option<String> {
    let id = id?;
    let entry = queue.entries().iter().find(|e| e.id == id);
    entry.map(|e| e.name.clone())
}

#[test]
fn shuffle_mixes_what_comes_next_and_can_be_undone() {
    let mut q = queue(40, 5);
    let before = names(&q);
    q.set_shuffled(true);
    let mixed = names(&q);
    assert_eq!(mixed[0], "5");
    assert_ne!(mixed, before);
    let next = q.next().unwrap();
    q.go_to(next);
    let playing = q.current().unwrap().name.clone();
    q.add(vec![entry(99)]);
    assert_eq!(name(&q, q.next()).unwrap(), "99");
    q.set_shuffled(false);
    assert_eq!(name(&q, q.next()).unwrap(), "99");
    let mut after = names(&q);
    after.retain(|n| n != "99");
    assert_eq!(after, before);
    assert_eq!(q.current().unwrap().name, playing);
}

#[test]
fn a_new_list_stays_shuffled_with_the_chosen_video_first() {
    let mut q = queue(2, 0);
    q.set_shuffled(true);
    q.set((0..40).map(entry).collect(), 7);
    assert!(q.is_shuffled());
    assert_eq!(names(&q)[0], "7");
    assert_eq!(q.current().unwrap().name, "7");
    q.set_shuffled(false);
    assert_eq!(names(&q)[7], "7");
}

#[test]
fn previous_restarts_after_three_seconds() {
    let q = queue(3, 1);
    let first = q.entries()[0].id;
    assert_eq!(q.back(Duration::from_secs(2)), Back::To(first));
    assert_eq!(q.back(Duration::from_secs(4)), Back::Restart);
    assert_eq!(queue(3, 0).back(Duration::ZERO), Back::Restart);
}

#[test]
fn next_moves_on_while_repeating_one() {
    let mut q = queue(3, 1);
    q.repeat = Repeat::One;
    assert_eq!(name(&q, q.after_end()).unwrap(), "1");
    assert_eq!(name(&q, q.next()).unwrap(), "2");
}

#[test]
fn the_end_stops_or_starts_again() {
    let mut q = queue(3, 2);
    assert_eq!((q.after_end(), q.next()), (None, None));
    q.repeat = Repeat::All;
    assert_eq!(name(&q, q.after_end()).unwrap(), "0");
}

#[test]
fn unavailable_videos_are_skipped() {
    let mut q = queue(5, 2);
    q.update(|e| e.available = !["1", "3"].contains(&e.name.as_str()));
    assert_eq!(name(&q, q.next()).unwrap(), "4");
    assert_eq!(q.back(Duration::ZERO), Back::To(q.entries()[0].id));
    q.update(|e| e.available = false);
    q.repeat = Repeat::One;
    assert_eq!(q.after_end(), None);
}

#[test]
fn entries_can_be_moved_and_removed_while_playing() {
    let mut q = queue(4, 1);
    let ids: Vec<u64> = q.entries().iter().map(|e| e.id).collect();
    q.move_to(ids[3], 0);
    assert_eq!(names(&q), ["3", "0", "1", "2"]);
    assert_eq!(name(&q, q.next()).unwrap(), "2");
    q.remove(ids[3]);
    q.remove(ids[1]);
    assert_eq!(names(&q), ["0", "2"]);
    assert!(q.current().is_none());
    assert_eq!(name(&q, q.next()).unwrap(), "2");
}

#[test]
fn random_replaces_the_queue_and_can_be_turned_off() {
    let mut q = queue(3, 1);
    let mut list: Vec<Entry> = (10..50).map(entry).collect();
    list[5].available = false;
    q.set_random(list);
    assert!(q.is_shuffled());
    assert_eq!(q.current().unwrap().id, q.entries()[0].id);
    let playing = q.current().unwrap().name.clone();
    let wanted: Vec<String> = (10..50)
        .filter(|n| *n != 15)
        .map(|n| n.to_string())
        .collect();
    assert_ne!(names(&q), wanted);
    q.set_shuffled(false);
    assert_eq!(names(&q), wanted);
    assert_eq!(q.current().unwrap().name, playing);
}

#[test]
fn random_mode_plays_every_other_video_once() {
    let mut q = queue(20, 12);
    q.set_shuffled(true);
    let mut played = vec![q.current().unwrap().name.clone()];
    assert_eq!(played[0], "12");
    while let Some(id) = q.next() {
        q.go_to(id);
        played.push(q.current().unwrap().name.clone());
    }
    assert_eq!(played.len(), 20);
    played.sort();
    played.dedup();
    assert_eq!(played.len(), 20);
}

#[test]
fn what_the_owner_added_stays_when_another_video_is_played() {
    let mut q = queue(3, 1);
    q.add(vec![entry(70)]);
    q.add(vec![entry(71), entry(72)]);
    assert_eq!(names(&q), ["0", "1", "70", "71", "72", "2"]);
    q.go_to(q.next().unwrap());
    // 70 plays now, so it counts as played. The others come after the new video.
    q.set((10..14).map(entry).collect(), 2);
    assert_eq!(names(&q), ["10", "11", "70", "12", "71", "72", "13"]);
    assert_eq!(q.current().unwrap().name, "12");

    // The same when nothing plays any more.
    q.stop(false);
    assert_eq!(names(&q), ["70", "71", "72"]);
    assert!(q.current().is_none());
    assert_eq!(name(&q, q.next()).unwrap(), "71");
    q.set((10..12).map(entry).collect(), 0);
    assert_eq!(names(&q), ["70", "10", "71", "72", "11"]);

    q.clear();
    assert!(q.entries().is_empty() && q.current().is_none() && q.next().is_none());
    q.set((10..12).map(entry).collect(), 0);
    assert_eq!(names(&q), ["10", "11"]);
}

#[test]
fn playing_a_video_the_owner_added_does_not_add_it_twice() {
    let mut q = queue(2, 0);
    q.add(vec![entry(11), entry(70), entry(13)]);
    q.set((10..15).map(entry).collect(), 3);
    assert_eq!(names(&q), ["10", "12", "11", "70", "13", "14"]);
    assert_eq!(q.current().unwrap().name, "13");
    q.set((10..15).map(entry).collect(), 1);
    assert_eq!(names(&q), ["10", "11", "70", "13", "12", "14"]);
    assert_eq!(name(&q, q.next()).unwrap(), "70");
}

#[test]
fn what_the_owner_added_comes_before_the_random_rest() {
    let mut q = queue(2, 0);
    q.set_shuffled(true);
    q.add(vec![entry(70), entry(71)]);
    q.set((10..40).map(entry).collect(), 5);
    assert!(q.is_shuffled());
    assert_eq!(names(&q)[..3], ["15", "70", "71"]);
    assert_eq!(names(&q).len(), 32);
    q.set_shuffled(false);
    assert_eq!(names(&q)[4..9], ["14", "15", "70", "71", "16"]);

    // Folders that random mode leaves out do not count for what the owner added.
    q.set_left_out(vec![(1, "v".into())]);
    q.clear();
    q.add(vec![entry_in("v", 80)]);
    q.set_random(
        (0..6)
            .map(|n| entry_in(["v", "w"][n as usize % 2], n))
            .collect(),
    );
    assert_eq!(names(&q)[1], "80");
    assert_eq!(names(&q).len(), 4);
}

#[test]
fn what_the_owner_added_can_be_put_back_later() {
    let mut q = queue(2, 0);
    q.add(vec![entry(70), entry(71), entry(72)]);
    q.go_to(q.entries()[2].id);
    assert_eq!(names(&q)[2], "71");
    // 71 was not finished, so it is the next one.
    let (items, played) = q.added(false);
    let item = QueueItem::Library;
    assert_eq!((items, played), (vec![item(70), item(71), item(72)], 1));
    assert_eq!(q.added(true).1, 2);

    let mut later = Queue::default();
    later.restore(vec![entry(70), entry(71), entry(72)], 1);
    assert!(later.current().is_none());
    assert_eq!(later.added(false).1, 1);
    assert_eq!(name(&later, later.resume()).unwrap(), "71");
    q.stop(false);
    assert_eq!(name(&q, q.resume()).unwrap(), "71");
    // At its end, it starts again at the top.
    later.restore(Vec::new(), 3);
    assert_eq!(name(&later, later.resume()).unwrap(), "70");
}
