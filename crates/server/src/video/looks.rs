//! What a video looks like: small still frames, evenly spread over it, that
//! a language model looks at. The worker that has the video takes them.

use campaigen_worker_api::Work;
use sqlx::PgConnection;
use uuid::Uuid;

use super::jobs;
use super::stills::small_jpeg;

/// How many frames of a video are taken at most, however long it is.
const MAX_FRAMES: i64 = 300;

/// How close frames are at most.
const CLOSEST_MS: i64 = 2_000;

/// How far apart the frames of a video are.
fn every_ms(duration_ms: i64) -> i64 {
    CLOSEST_MS.max((duration_ms + MAX_FRAMES - 1) / MAX_FRAMES)
}

/// Has the worker that has the video take its frames, or those that lack,
/// unless they are there or it is asked already. Without a worker they wait
/// until one adds the video again. The video has to be locked.
pub(super) async fn ask(
    db: &mut PgConnection,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<(), sqlx::Error> {
    let source = sqlx::query!(
        "select worker_id, content_hash, duration_ms from video_sources
         where id = $1",
        source_id
    )
    .fetch_one(&mut *db)
    .await?;
    let Some(worker_id) = source.worker_id else {
        return Ok(());
    };
    let done = sqlx::query_scalar!(
        r#"select exists (select 1 from source_looks
                          where source_id = $1 and finished_at is not null)
                  or exists (select 1 from worker_jobs
                             where source_id = $1 and work->>'kind' = 'look'
                               and status in ('waiting', 'claimed')) as "done!""#,
        source_id
    )
    .fetch_one(&mut *db)
    .await?;
    if done {
        return Ok(());
    }
    let every_ms = every_ms(source.duration_ms);
    sqlx::query!(
        "insert into source_looks (source_id, every_ms) values ($1, $2)
         on conflict (source_id) do nothing",
        source_id,
        every_ms
    )
    .execute(&mut *db)
    .await?;
    let unsigned = |ms: i64| u64::try_from(ms).expect("a check keeps lengths positive");
    let work = Work::Look {
        source_id,
        content_hash: source.content_hash,
        duration_ms: unsigned(source.duration_ms),
        every_ms: unsigned(every_ms),
        // Set to how things stand when the job is claimed.
        from_ms: 0,
    };
    jobs::ask_worker(db, organisation_id, worker_id, Some(source_id), &work).await
}

/// Where the first frame that lacks is from.
pub(super) async fn next_ms(db: &mut PgConnection, source_id: Uuid) -> Result<u64, sqlx::Error> {
    let next = sqlx::query_scalar!(
        r#"select coalesce(max(f.at_ms) + l.every_ms, 0) as "next!"
           from source_looks l left join source_frames f on f.source_id = l.source_id
           where l.source_id = $1 group by l.source_id"#,
        source_id
    )
    .fetch_one(db)
    .await?;
    Ok(u64::try_from(next).expect("a check keeps moments from being negative"))
}

/// Keeps a frame of a video. One from a moment that has one is left as it
/// is. Returns whether it is a small JPEG from one of the video's moments.
pub(super) async fn keep_frame(
    db: &mut PgConnection,
    source_id: Uuid,
    at_ms: u64,
    jpeg_base64: &str,
) -> Result<bool, sqlx::Error> {
    let (Some(jpeg), Ok(at_ms)) = (small_jpeg(jpeg_base64), i64::try_from(at_ms)) else {
        return Ok(false);
    };
    let within = sqlx::query_scalar!(
        r#"select exists (select 1 from source_looks l
                          join video_sources s on s.id = l.source_id
                          where l.source_id = $1 and $2::bigint < s.duration_ms
                            and $2 % l.every_ms = 0) as "within!""#,
        source_id,
        at_ms
    )
    .fetch_one(&mut *db)
    .await?;
    if within {
        sqlx::query!(
            "insert into source_frames (source_id, at_ms, jpeg) values ($1, $2, $3)
             on conflict (source_id, at_ms) do nothing",
            source_id,
            at_ms,
            jpeg
        )
        .execute(db)
        .await?;
    }
    Ok(within)
}

/// Marks the frames of a video as all taken.
pub(super) async fn finish(db: &mut PgConnection, source_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "update source_looks set finished_at = now() where source_id = $1",
        source_id
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_has_at_most_three_hundred_frames_and_none_closer_than_two_seconds() {
        for (duration_ms, wanted) in [
            (1, 2_000),
            (600_000, 2_000),
            (600_001, 2_001),
            (8 * 3_600_000, 96_000),
        ] {
            let every = every_ms(duration_ms);

            assert_eq!(every, wanted, "{duration_ms}");
            assert!((duration_ms - 1) / every < MAX_FRAMES);
        }
    }
}
