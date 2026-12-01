use twilight_interactions::command::{CommandModel, CreateCommand};

use super::{Command, CommandCtx, view};
use crate::{
    error::{BotError, UserError},
    player::Queue,
    ui::{self, Reply},
};

#[derive(Debug, CommandModel, CreateCommand)]
#[command(
    name = "queue",
    desc = "Show what's playing and what comes next",
    contexts = "guild"
)]
pub(super) struct ShowQueue {
    #[command(desc = "Page to show", min_value = 1)]
    page: Option<i64>,
}

impl Command for ShowQueue {
    async fn run(self, ctx: &CommandCtx<'_>) -> Result<Reply, BotError> {
        let player = ctx
            .app
            .players
            .get(ctx.guild_id)
            .ok_or(UserError::NothingPlaying)?;
        let requested = self
            .page
            .and_then(|page| usize::try_from(page).ok())
            .unwrap_or(1);
        Ok(player.view(|queue| render(queue, requested)))
    }
}

fn render(queue: &Queue, requested: usize) -> Reply {
    let upcoming = queue.upcoming();
    let page = ui::paginate(upcoming.len(), requested);
    let lines = upcoming
        .iter()
        .enumerate()
        .skip(page.first_index)
        .take(ui::QUEUE_PAGE_SIZE)
        .map(|(index, entry)| ui::QueueLine {
            position: index + 1,
            track: view::track(&entry.track),
            group: entry
                .slot
                .and_then(|slot| queue.group(slot.group))
                .map(|group| &*group.title),
        })
        .collect();
    ui::queue_page(&ui::QueuePageView {
        now: queue.current().map(|entry| view::track(&entry.track)),
        lines,
        page: page.number,
        pages: page.count,
        total: upcoming.len(),
        total_secs: upcoming
            .iter()
            .filter_map(|entry| entry.track.duration_secs)
            .map(|secs| u64::from(secs.get()))
            .sum(),
        repeat: view::repeat(queue.loop_mode()),
    })
}
