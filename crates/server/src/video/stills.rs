//! Still frames of the proposed cuts, taken by the worker that has the
//! video. They are the only pictures of a source that leave its computer.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use campaigen_worker_api::{MAX_STILL_BYTES, StillAt, Work};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::cuts::CutsError;
use super::jobs;

/// How many stills one job takes at most.
const STILLS_PER_JOB: i64 = 50;

/// How every JPEG starts.
const JPEG_START: [u8; 3] = [0xff, 0xd8, 0xff];

/// Has the worker that has the video take the stills its cuts lack, if any
/// do and it is not asked already. Without a worker they wait until one
/// adds the video again. What to take is settled when the job is claimed, so
/// a second job asked for at the same moment finds nothing to do.
pub(super) async fn ask(
    db: &mut PgConnection,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<(), sqlx::Error> {
    let source = sqlx::query!(
        r#"select s.worker_id, s.content_hash,
                  exists (select 1 from worker_jobs j
                          where j.source_id = s.id and j.work->>'kind' = 'stills'
                            and j.status = 'waiting') as "asked!"
           from video_sources s where s.id = $1"#,
        source_id
    )
    .fetch_one(&mut *db)
    .await?;
    let Some(worker_id) = source.worker_id.filter(|_| !source.asked) else {
        return Ok(());
    };
    if missing(&mut *db, source_id).await?.is_empty() {
        return Ok(());
    }
    let work = Work::Stills {
        source_id,
        content_hash: source.content_hash,
        stills: Vec::new(),
    };
    jobs::ask_worker(db, organisation_id, worker_id, Some(source_id), &work).await
}

/// The stills the video's cuts lack: of those not declined, where the
/// middle is now.
pub(super) async fn missing(
    db: &mut PgConnection,
    source_id: Uuid,
) -> Result<Vec<StillAt>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"select c.id, (c.from_ms + c.to_ms) / 2 as "at_ms!"
           from video_cuts c left join cut_stills s on s.cut_id = c.id
           where c.source_id = $1 and c.status <> 'declined'
             and s.at_ms is distinct from (c.from_ms + c.to_ms) / 2
           order by c.from_ms limit $2"#,
        source_id,
        STILLS_PER_JOB
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| StillAt {
            cut_id: row.id,
            at_ms: u64::try_from(row.at_ms).expect("a check keeps moments from being negative"),
        })
        .collect())
}

/// The picture in `jpeg_base64`, if it is a JPEG and not too large.
pub(super) fn small_jpeg(jpeg_base64: &str) -> Option<Vec<u8>> {
    STANDARD
        .decode(jpeg_base64)
        .ok()
        .filter(|jpeg| jpeg.len() <= MAX_STILL_BYTES && jpeg.starts_with(&JPEG_START))
}

/// Keeps a still of one of the video's cuts, unless the cut's middle has
/// moved since. Returns whether it is a small JPEG.
pub(super) async fn keep(
    db: &mut PgConnection,
    source_id: Uuid,
    still: StillAt,
    jpeg_base64: &str,
) -> Result<bool, sqlx::Error> {
    let (Some(jpeg), Ok(at_ms)) = (small_jpeg(jpeg_base64), i64::try_from(still.at_ms)) else {
        return Ok(false);
    };
    sqlx::query!(
        "insert into cut_stills (cut_id, at_ms, jpeg)
         select id, $3, $4 from video_cuts
         where id = $1 and source_id = $2 and (from_ms + to_ms) / 2 = $3
         on conflict (cut_id) do update set at_ms = excluded.at_ms, jpeg = excluded.jpeg",
        still.cut_id,
        source_id,
        at_ms,
        jpeg
    )
    .execute(db)
    .await?;
    Ok(true)
}

/// Asks for the stills the video's cuts lack once more, after taking them
/// failed.
pub async fn ask_again(
    db: &PgPool,
    organisation_id: Uuid,
    source_id: Uuid,
) -> Result<(), CutsError> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "select id from video_sources where organisation_id = $1 and id = $2",
        organisation_id,
        source_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(CutsError::NotFound)?;
    ask(&mut tx, organisation_id, source_id).await?;
    tx.commit().await?;
    Ok(())
}

/// The still of a cut from `at_ms`, as a JPEG.
pub async fn read(
    db: &PgPool,
    organisation_id: Uuid,
    cut_id: Uuid,
    at_ms: i64,
) -> Result<Vec<u8>, CutsError> {
    sqlx::query_scalar!(
        "select s.jpeg from cut_stills s join video_cuts c on c.id = s.cut_id
         where c.organisation_id = $1 and c.id = $2 and s.at_ms = $3",
        organisation_id,
        cut_id,
        at_ms
    )
    .fetch_optional(db)
    .await?
    .ok_or(CutsError::NotFound)
}
