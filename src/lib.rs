use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use worker::d1::D1Type;
use worker::*;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct ApiError {
    error: String,
}

#[derive(Debug, Serialize)]
struct ApiMessage {
    message: String,
}

fn json_error(message: &str, status: u16) -> Result<Response> {
    Ok(Response::from_json(&ApiError {
        error: message.to_string(),
    })?
    .with_status(status))
}

fn with_cors(mut res: Response) -> Result<Response> {
    let headers = res.headers_mut();
    headers.set("Access-Control-Allow-Origin", "*")?;
    headers.set(
        "Access-Control-Allow-Methods",
        "GET, POST, PUT, DELETE, OPTIONS",
    )?;
    headers.set(
        "Access-Control-Allow-Headers",
        "Content-Type, Authorization, X-Owner-Token",
    )?;
    headers.set("Access-Control-Max-Age", "86400")?;
    Ok(res)
}

fn db(ctx: &RouteContext<()>) -> Result<D1Database> {
    ctx.env.d1("DB")
}

fn bucket(ctx: &RouteContext<()>) -> Result<Bucket> {
    ctx.env.bucket("BUCKET")
}

fn parse_id(ctx: &RouteContext<()>) -> std::result::Result<i64, Result<Response>> {
    let raw = ctx
        .param("id")
        .ok_or_else(|| json_error("Missing id parameter", 400))?;
    raw.parse::<i64>()
        .map_err(|_| json_error("Invalid id parameter", 400))
}

fn now_ms() -> i64 {
    Date::now().as_millis() as i64
}

fn generate_owner_token() -> std::result::Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("Failed to generate token: {e}"))?;
    Ok(hex::encode(bytes))
}

fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

fn normalize_phone(raw: &str) -> String {
    // Keep digits and a leading '+'. Front assumes WhatsApp/phone.
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(trimmed.len());
    for (i, ch) in trimmed.chars().enumerate() {
        if ch.is_ascii_digit() || (ch == '+' && i == 0) {
            out.push(ch);
        }
    }
    out
}

fn query_param(req: &Request, name: &str) -> Option<String> {
    let url = req.url().ok()?;
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn extract_owner_token(req: &Request) -> Option<String> {
    // Prefer explicit header, then Authorization: Bearer, then ?token=.
    if let Ok(Some(value)) = req.headers().get("X-Owner-Token") {
        let v = value.trim().to_string();
        if !v.is_empty() {
            return Some(v);
        }
    }
    if let Ok(Some(value)) = req.headers().get("Authorization") {
        let v = value.trim();
        if let Some(rest) = v.strip_prefix("Bearer ") {
            let token = rest.trim().to_string();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    query_param(req, "token").and_then(|v| {
        let t = v.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    })
}

const VALID_KINDS: &[&str] = &["need", "offer", "stray"];
const VALID_CATEGORIES: &[&str] = &[
    "rescate",
    "movil",
    "transito",
    "galpon",
    "alimentos",
    "materiales",
    "veterinaria",
    "voluntarios",
    "perdidos",
    "otra",
];
const VALID_ZONES: &[&str] = &[
    "Resistencia",
    "Fontana",
    "Barranqueras",
    "Corrientes capital",
    "Otra zona",
];

const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024; // 10 MB
const MAX_IMAGES_PER_POST: i64 = 4;

fn allowed_image_content_type(content_type: &str) -> bool {
    matches!(
        content_type,
        "image/jpeg" | "image/png" | "image/webp" | "image/avif"
    )
}

fn image_ext_for_content_type(content_type: &str) -> &'static str {
    match content_type {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/avif" => "avif",
        _ => "bin",
    }
}

fn sniff_image_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 8
        && bytes[0] == 0x89
        && bytes[1] == 0x50
        && bytes[2] == 0x4E
        && bytes[3] == 0x47
        && bytes[4] == 0x0D
        && bytes[5] == 0x0A
        && bytes[6] == 0x1A
        && bytes[7] == 0x0A
    {
        return Some("image/png");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("image/avif");
        }
    }
    None
}

fn generate_id() -> std::result::Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("Failed to generate id: {e}"))?;
    Ok(hex::encode(bytes))
}

// ---------------------------------------------------------------------------
// Pet model (existing sample endpoints)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pet {
    id: i64,
    name: String,
    species: String,
    age: i64,
    adopted: i64, // 0 = false, 1 = true (SQLite/D1)
}

#[derive(Debug, Deserialize)]
struct CreatePet {
    name: String,
    species: String,
    age: i64,
    adopted: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct UpdatePet {
    name: Option<String>,
    species: Option<String>,
    age: Option<i64>,
    adopted: Option<bool>,
}

// ---------------------------------------------------------------------------
// Post model (avisos)
// ---------------------------------------------------------------------------

/// API response for a post. Field names match the frontend contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Post {
    id: i64,
    name: String,
    kind: String,
    category: String,
    title: String,
    details: String,
    zone: String,
    lat: f64,
    lng: f64,
    /// Teléfono de contacto (opcional). Se expone como "contact" para el front.
    #[serde(rename = "contact")]
    contact_phone: String,
    urgent: bool,
    /// Epoch milliseconds.
    #[serde(rename = "createdAt")]
    created_at: i64,
    #[serde(default)]
    images: Vec<PostImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PostImage {
    id: String,
    url: String,
    #[serde(rename = "contentType")]
    content_type: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: i64,
    #[serde(rename = "createdAt")]
    created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct PostImageRow {
    id: String,
    post_id: i64,
    r2_key: String,
    content_type: String,
    size_bytes: i64,
    created_at: i64,
}

impl PostImageRow {
    fn into_api(self) -> PostImage {
        PostImage {
            url: format!("/api/images/{}", self.id),
            id: self.id,
            content_type: self.content_type,
            size_bytes: self.size_bytes,
            created_at: self.created_at,
        }
    }
}

/// Row shape as stored in D1 (urgent as integer). Mapped to Post for responses.
#[derive(Debug, Clone, Deserialize)]
struct PostRow {
    id: i64,
    name: String,
    kind: String,
    category: String,
    title: String,
    details: String,
    zone: String,
    lat: f64,
    lng: f64,
    contact_phone: String,
    urgent: i64,
    created_at: i64,
}

impl From<PostRow> for Post {
    fn from(row: PostRow) -> Self {
        Post {
            id: row.id,
            name: row.name,
            kind: row.kind,
            category: row.category,
            title: row.title,
            details: row.details,
            zone: row.zone,
            lat: row.lat,
            lng: row.lng,
            contact_phone: row.contact_phone,
            urgent: row.urgent != 0,
            created_at: row.created_at,
            images: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct CreatePost {
    name: String,
    kind: String,
    category: String,
    title: String,
    #[serde(default)]
    details: String,
    zone: String,
    lat: f64,
    lng: f64,
    /// El front envía "contact"; aceptamos también "contact_phone".
    #[serde(default, alias = "contact_phone")]
    contact: String,
    #[serde(default)]
    urgent: bool,
}

#[derive(Debug, Serialize)]
struct CreatePostResponse {
    #[serde(flatten)]
    post: Post,
    /// Token en texto plano: se devuelve UNA sola vez. El cliente debe guardarlo
    /// para poder resolver/borrar el aviso.
    #[serde(rename = "ownerToken")]
    owner_token: String,
}

#[derive(Debug, Deserialize)]
struct DeletePostBody {
    /// "resolved" | "deleted" | "deleted_by_owner" | "moderation"
    reason: Option<String>,
    #[serde(rename = "ownerToken", alias = "owner_token", alias = "token")]
    owner_token: Option<String>,
}

fn validate_create_post(input: &CreatePost) -> std::result::Result<(), String> {
    let name = input.name.trim();
    let title = input.title.trim();
    let details = input.details.trim();
    let contact = normalize_phone(&input.contact);

    if name.is_empty() || name.chars().count() > 40 {
        return Err("Field 'name' is required and must be <= 40 characters".into());
    }
    if title.is_empty() || title.chars().count() > 80 {
        return Err("Field 'title' is required and must be <= 80 characters".into());
    }
    if details.chars().count() > 600 {
        return Err("Field 'details' must be <= 600 characters".into());
    }
    if contact.chars().count() > 30 {
        return Err("Field 'contact' must be <= 30 characters".into());
    }
    if !VALID_KINDS.contains(&input.kind.as_str()) {
        return Err("Field 'kind' must be one of: need, offer, stray".into());
    }
    if !VALID_CATEGORIES.contains(&input.category.as_str()) {
        return Err("Field 'category' is invalid".into());
    }
    if !VALID_ZONES.contains(&input.zone.as_str()) {
        return Err("Field 'zone' is invalid".into());
    }
    if !input.lat.is_finite() || input.lat < -90.0 || input.lat > 90.0 {
        return Err("Field 'lat' must be a valid latitude".into());
    }
    if !input.lng.is_finite() || input.lng < -180.0 || input.lng > 180.0 {
        return Err("Field 'lng' must be a valid longitude".into());
    }
    Ok(())
}

fn normalize_removal_reason(raw: Option<&str>) -> std::result::Result<&'static str, String> {
    match raw.unwrap_or("deleted_by_owner") {
        "resolved" => Ok("resolved"),
        "deleted" | "deleted_by_owner" => Ok("deleted_by_owner"),
        "moderation" => Ok("moderation"),
        _ => Err("Field 'reason' must be one of: resolved, deleted, moderation".into()),
    }
}

// ---------------------------------------------------------------------------
// Router / entrypoints
// ---------------------------------------------------------------------------

#[event(fetch)]
async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();

    let router = Router::new();

    let response = router
        // Health
        .get("/health", |_, _| {
            Response::from_json(&serde_json::json!({
                "status": "ok",
                "service": "patitas-en-red-api"
            }))
        })
        // Posts (avisos) - contrato del front
        .get_async("/api/posts", list_posts)
        .get_async("/api/posts/:id", get_post)
        .post_async("/api/posts", create_post)
        .delete_async("/api/posts/:id", delete_post)
        // Post images (R2)
        .post_async("/api/posts/:id/images", upload_post_image)
        .delete_async("/api/posts/:id/images/:image_id", delete_post_image)
        .get_async("/api/images/:id", get_image)
        // Feedback
        .post_async("/api/feedback", create_feedback)
        // Pets - REST endpoints (sample)
        .get_async("/api/v1/pets", list_pets)
        .get_async("/api/v1/pets/:id", get_pet)
        .post_async("/api/v1/pets", create_pet)
        .put_async("/api/v1/pets/:id", update_pet)
        .delete_async("/api/v1/pets/:id", delete_pet)
        // CORS preflight
        .options("/*catchall", |_, _| Response::empty())
        // Fallback
        .or_else_any_method_async("/*catchall", |_, _| async move { json_error("Not Found", 404) })
        .run(req, env)
        .await?;

    with_cors(response)
}

/// Cron trigger: purga definitiva de avisos dados de baja hace más de 24 h.
/// Configurar en wrangler.toml:
/// [triggers]
/// crons = ["0 * * * *"]
#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    console_error_panic_hook::set_once();
    let Ok(d1) = env.d1("DB") else {
        console_error!("scheduled purge: missing DB binding");
        return;
    };

    let cutoff = now_ms() - 24 * 60 * 60 * 1000;

    if let Ok(r2) = env.bucket("BUCKET") {
        #[derive(Deserialize)]
        struct KeyRow {
            r2_key: String,
        }
        if let Ok(stmt) = d1
            .prepare(
                "SELECT pi.r2_key
                 FROM post_images pi
                 INNER JOIN posts p ON p.id = pi.post_id
                 WHERE p.removed_at IS NOT NULL AND p.removed_at < ?1 AND p.purged_at IS NULL",
            )
            .bind_refs(&[D1Type::Real(cutoff as f64)])
        {
            if let Ok(res) = stmt.all().await {
                if let Ok(rows) = res.results::<KeyRow>() {
                    let keys: Vec<String> = rows.into_iter().map(|r| r.r2_key).collect();
                    for chunk in keys.chunks(1000) {
                        if let Err(e) = r2.delete_multiple(chunk.to_vec()).await {
                            console_error!("scheduled purge: r2 delete_multiple failed: {e}");
                        }
                    }
                }
            }
        }
    }

    let stmt = match d1
        .prepare(
            "DELETE FROM posts WHERE removed_at IS NOT NULL AND removed_at < ?1 AND purged_at IS NULL",
        )
        .bind_refs(&[D1Type::Real(cutoff as f64)])
    {
        Ok(s) => s,
        Err(e) => {
            console_error!("scheduled purge: prepare failed: {e}");
            return;
        }
    };

    match stmt.run().await {
        Ok(_) => {
            console_log!("scheduled purge: ok (cutoff_ms={cutoff})");
        }
        Err(e) => console_error!("scheduled purge: run failed: {e}"),
    }
}

async fn fetch_images_for_post(d1: &D1Database, post_id: i64) -> Result<Vec<PostImage>> {
    let rows: Vec<PostImageRow> = d1
        .prepare(
            "SELECT id, post_id, r2_key, content_type, size_bytes, created_at
             FROM post_images WHERE post_id = ?1 ORDER BY created_at ASC, id ASC",
        )
        .bind_refs(&[D1Type::Integer(post_id as i32)])?
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(PostImageRow::into_api).collect())
}

async fn attach_images_to_posts(d1: &D1Database, posts: &mut [Post]) -> Result<()> {
    if posts.is_empty() {
        return Ok(());
    }
    let rows: Vec<PostImageRow> = d1
        .prepare(
            "SELECT pi.id, pi.post_id, pi.r2_key, pi.content_type, pi.size_bytes, pi.created_at
             FROM post_images pi
             INNER JOIN posts p ON p.id = pi.post_id
             WHERE p.removed_at IS NULL
             ORDER BY pi.created_at ASC, pi.id ASC",
        )
        .all()
        .await?
        .results()?;

    let mut by_post: std::collections::HashMap<i64, Vec<PostImage>> =
        std::collections::HashMap::new();
    for row in rows {
        let post_id = row.post_id;
        by_post.entry(post_id).or_default().push(row.into_api());
    }
    for post in posts.iter_mut() {
        if let Some(images) = by_post.remove(&post.id) {
            post.images = images;
        }
    }
    Ok(())
}

async fn verify_post_owner(
    d1: &D1Database,
    post_id: i64,
    owner_token: &str,
) -> Result<Option<Response>> {
    let row: Option<PostRow> = d1
        .prepare(&format!("{POST_SELECT} WHERE id = ?1 AND removed_at IS NULL"))
        .bind_refs(&[D1Type::Integer(post_id as i32)])?
        .first(None)
        .await?;

    if row.is_none() {
        return Ok(Some(json_error("Post not found", 404)?));
    }

    let ok: Option<serde_json::Value> = d1
        .prepare(
            "SELECT id FROM posts WHERE id = ?1 AND owner_token_hash = ?2 AND removed_at IS NULL",
        )
        .bind_refs(&[
            D1Type::Integer(post_id as i32),
            D1Type::Text(&hash_token(owner_token)),
        ])?
        .first(None)
        .await?;

    if ok.is_none() {
        return Ok(Some(json_error("Invalid owner token", 403)?));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Post handlers
// ---------------------------------------------------------------------------

const POST_SELECT: &str = "SELECT id, name, kind, category, title, details, zone, lat, lng, contact_phone, urgent, created_at FROM posts";

async fn list_posts(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let d1 = db(&ctx)?;
    let query = format!(
        "{POST_SELECT} WHERE removed_at IS NULL ORDER BY urgent DESC, created_at DESC, id DESC LIMIT 500"
    );
    let result = d1.prepare(&query).all().await?;
    let rows: Vec<PostRow> = result.results()?;
    let mut posts: Vec<Post> = rows.into_iter().map(Post::from).collect();
    attach_images_to_posts(&d1, &mut posts).await?;
    Response::from_json(&posts)
}

async fn get_post(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let d1 = db(&ctx)?;
    let query = format!("{POST_SELECT} WHERE id = ?1 AND removed_at IS NULL");
    let row: Option<PostRow> = d1
        .prepare(&query)
        .bind_refs(&[D1Type::Integer(id as i32)])?
        .first(None)
        .await?;

    match row {
        Some(row) => {
            let mut post = Post::from(row);
            post.images = fetch_images_for_post(&d1, post.id).await?;
            Response::from_json(&post)
        }
        None => json_error("Post not found", 404),
    }
}

async fn create_post(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body: CreatePost = match req.json().await {
        Ok(body) => body,
        Err(_) => return json_error("Invalid JSON body", 400),
    };

    if let Err(msg) = validate_create_post(&body) {
        return json_error(&msg, 400);
    }

    let name = body.name.trim().to_string();
    let title = body.title.trim().to_string();
    let details = body.details.trim().to_string();
    let contact = normalize_phone(&body.contact);
    let urgent: i64 = if body.urgent { 1 } else { 0 };
    let created_at = now_ms();

    let owner_token = match generate_owner_token() {
        Ok(t) => t,
        Err(e) => return json_error(&e, 500),
    };
    let owner_token_hash = hash_token(&owner_token);

    let d1 = db(&ctx)?;
    let stmt = d1
        .prepare(
            "INSERT INTO posts (kind, category, title, details, name, zone, lat, lng, contact_phone, urgent, owner_token_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             RETURNING id, name, kind, category, title, details, zone, lat, lng, contact_phone, urgent, created_at",
        )
        .bind_refs(&[
            D1Type::Text(&body.kind),
            D1Type::Text(&body.category),
            D1Type::Text(&title),
            D1Type::Text(&details),
            D1Type::Text(&name),
            D1Type::Text(&body.zone),
            D1Type::Real(body.lat),
            D1Type::Real(body.lng),
            D1Type::Text(&contact),
            D1Type::Integer(urgent as i32),
            D1Type::Text(&owner_token_hash),
            D1Type::Real(created_at as f64),
        ])?;

    let row: Option<PostRow> = stmt.first(None).await?;
    match row {
        Some(row) => {
            let response = CreatePostResponse {
                post: Post::from(row),
                owner_token,
            };
            Ok(Response::from_json(&response)?.with_status(201))
        }
        None => json_error("Failed to create post", 500),
    }
}

async fn delete_post(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    // Reason can come from query (?reason=resolved) or JSON body.
    let reason_param = query_param(&req, "reason");

    // Token from header/query first; body as fallback (optional).
    let mut owner_token = extract_owner_token(&req);
    let mut reason_from_body: Option<String> = None;
    if owner_token.is_none() || reason_param.is_none() {
        // Try to parse body if present; ignore parse errors (empty body is common for DELETE).
        if let Ok(body) = req.json::<DeletePostBody>().await {
            if owner_token.is_none() {
                owner_token = body.owner_token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
            }
            reason_from_body = body.reason;
        }
    }

    let reason_raw = reason_param.or(reason_from_body);
    let reason = match normalize_removal_reason(reason_raw.as_deref()) {
        Ok(r) => r,
        Err(msg) => return json_error(&msg, 400),
    };

    let Some(owner_token) = owner_token else {
        return json_error("Missing owner token (X-Owner-Token header)", 401);
    };

    let owner_token_hash = hash_token(&owner_token);
    let d1 = db(&ctx)?;

    // Verify ownership and current state.
    let existing: Option<PostRow> = d1
        .prepare(&format!("{POST_SELECT} WHERE id = ?1"))
        .bind_refs(&[D1Type::Integer(id as i32)])?
        .first(None)
        .await?;

    let Some(_existing) = existing else {
        return json_error("Post not found", 404);
    };

    // Only the owner can delete/resolve. Also ensure it's still active.
    let removed_at = now_ms();
    let result = d1
        .prepare(
            "UPDATE posts SET removed_at = ?1, removal_reason = ?2
             WHERE id = ?3 AND owner_token_hash = ?4 AND removed_at IS NULL
             RETURNING id",
        )
        .bind_refs(&[
            D1Type::Real(removed_at as f64),
            D1Type::Text(reason),
            D1Type::Integer(id as i32),
            D1Type::Text(&owner_token_hash),
        ])?
        .all()
        .await?;

    let rows: Vec<serde_json::Value> = result.results()?;
    if rows.is_empty() {
        // Distinguish wrong token vs already removed.
        let still_active: Option<serde_json::Value> = d1
            .prepare("SELECT id FROM posts WHERE id = ?1 AND removed_at IS NULL")
            .bind_refs(&[D1Type::Integer(id as i32)])?
            .first(None)
            .await?;
        if still_active.is_some() {
            return json_error("Invalid owner token", 403);
        }
        return json_error("Post not found", 404);
    }

    Response::from_json(&ApiMessage {
        message: format!("Post {id} removed ({reason})"),
    })
}

// ---------------------------------------------------------------------------
// Pet handlers (existing sample endpoints)
// ---------------------------------------------------------------------------

async fn list_pets(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let d1 = db(&ctx)?;
    let stmt = d1.prepare("SELECT id, name, species, age, adopted FROM pets ORDER BY id DESC");
    let result = stmt.all().await?;
    let pets: Vec<Pet> = result.results()?;
    Response::from_json(&pets)
}

async fn get_pet(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let d1 = db(&ctx)?;
    let stmt = d1
        .prepare("SELECT id, name, species, age, adopted FROM pets WHERE id = ?1")
        .bind_refs(&[D1Type::Integer(id as i32)])?;

    let pet: Option<Pet> = stmt.first(None).await?;
    match pet {
        Some(pet) => Response::from_json(&pet),
        None => json_error("Pet not found", 404),
    }
}

async fn create_pet(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body: CreatePet = match req.json().await {
        Ok(body) => body,
        Err(_) => return json_error("Invalid JSON body", 400),
    };

    if body.name.trim().is_empty() || body.species.trim().is_empty() {
        return json_error("Fields 'name' and 'species' are required", 400);
    }
    if body.age < 0 {
        return json_error("Field 'age' must be >= 0", 400);
    }

    let adopted = if body.adopted.unwrap_or(false) { 1 } else { 0 };
    let d1 = db(&ctx)?;

    let stmt = d1
        .prepare(
            "INSERT INTO pets (name, species, age, adopted) VALUES (?1, ?2, ?3, ?4) RETURNING id, name, species, age, adopted",
        )
        .bind_refs(&[
            D1Type::Text(&body.name),
            D1Type::Text(&body.species),
            D1Type::Integer(body.age as i32),
            D1Type::Integer(adopted),
        ])?;

    let pet: Option<Pet> = stmt.first(None).await?;
    match pet {
        Some(pet) => Ok(Response::from_json(&pet)?.with_status(201)),
        None => json_error("Failed to create pet", 500),
    }
}

async fn update_pet(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let body: UpdatePet = match req.json().await {
        Ok(body) => body,
        Err(_) => return json_error("Invalid JSON body", 400),
    };

    if body.name.is_none() && body.species.is_none() && body.age.is_none() && body.adopted.is_none() {
        return json_error("No fields to update", 400);
    }
    if let Some(age) = body.age {
        if age < 0 {
            return json_error("Field 'age' must be >= 0", 400);
        }
    }

    let d1 = db(&ctx)?;

    let existing: Option<Pet> = d1
        .prepare("SELECT id, name, species, age, adopted FROM pets WHERE id = ?1")
        .bind_refs(&[D1Type::Integer(id as i32)])?
        .first(None)
        .await?;

    let existing = match existing {
        Some(pet) => pet,
        None => return json_error("Pet not found", 404),
    };

    let name = body.name.unwrap_or(existing.name);
    let species = body.species.unwrap_or(existing.species);
    let age = body.age.unwrap_or(existing.age);
    let adopted: i64 = match body.adopted {
        Some(v) => if v { 1 } else { 0 },
        None => existing.adopted,
    };

    if name.trim().is_empty() || species.trim().is_empty() {
        return json_error("Fields 'name' and 'species' cannot be empty", 400);
    }

    let updated: Option<Pet> = d1
        .prepare(
            "UPDATE pets SET name = ?1, species = ?2, age = ?3, adopted = ?4 WHERE id = ?5 RETURNING id, name, species, age, adopted",
        )
        .bind_refs(&[
            D1Type::Text(&name),
            D1Type::Text(&species),
            D1Type::Integer(age as i32),
            D1Type::Integer(adopted as i32),
            D1Type::Integer(id as i32),
        ])?
        .first(None)
        .await?;

    match updated {
        Some(pet) => Response::from_json(&pet),
        None => json_error("Pet not found", 404),
    }
}

async fn delete_pet(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let d1 = db(&ctx)?;
    let result = d1
        .prepare("DELETE FROM pets WHERE id = ?1 RETURNING id")
        .bind_refs(&[D1Type::Integer(id as i32)])?
        .all()
        .await?;

    let deleted: Vec<serde_json::Value> = result.results()?;
    if deleted.is_empty() {
        return json_error("Pet not found", 404);
    }

    Response::from_json(&ApiMessage {
        message: format!("Pet {} deleted", id),
    })
}

// ---------------------------------------------------------------------------
// Post image handlers (R2 + D1)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct CountRow {
    count: i64,
}

async fn upload_post_image(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let post_id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let Some(owner_token) = extract_owner_token(&req) else {
        return json_error("Missing owner token (X-Owner-Token header)", 401);
    };

    // Fast reject obviously oversized requests before buffering multipart form data.
    if let Ok(Some(cl)) = req.headers().get("Content-Length") {
        if let Ok(len) = cl.trim().parse::<usize>() {
            if len > MAX_IMAGE_BYTES + 64 * 1024 {
                return json_error("Image exceeds 10 MB limit", 413);
            }
        }
    }

    let d1 = db(&ctx)?;
    if let Some(resp) = verify_post_owner(&d1, post_id, &owner_token).await? {
        return Ok(resp);
    }

    let count_row: Option<CountRow> = d1
        .prepare("SELECT COUNT(*) AS count FROM post_images WHERE post_id = ?1")
        .bind_refs(&[D1Type::Integer(post_id as i32)])?
        .first(None)
        .await?;

    if count_row.map(|r| r.count).unwrap_or(0) >= MAX_IMAGES_PER_POST {
        return json_error("Maximum 4 images per post", 400);
    }

    let form = match req.form_data().await {
        Ok(form) => form,
        Err(_) => return json_error("Expected multipart/form-data body", 400),
    };

    let entry = form.get("image").or_else(|| form.get("file"));
    let Some(FormEntry::File(file)) = entry else {
        return json_error("Missing 'image' file field", 400);
    };

    if file.size() > MAX_IMAGE_BYTES {
        return json_error("Image exceeds 10 MB limit", 413);
    }

    let bytes = file.bytes().await?;
    if bytes.is_empty() {
        return json_error("Image file is empty", 400);
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return json_error("Image exceeds 10 MB limit", 413);
    }

    let declared_type = file
        .type_()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if !declared_type.is_empty() && !allowed_image_content_type(&declared_type) {
        return json_error(
            "Unsupported media type. Allowed: image/jpeg, image/png, image/webp, image/avif",
            415,
        );
    }

    let Some(sniffed_type) = sniff_image_content_type(&bytes) else {
        return json_error("Unsupported or invalid image file", 415);
    };

    if !declared_type.is_empty() && declared_type != sniffed_type {
        return json_error("Image content does not match declared Content-Type", 415);
    }

    let id = match generate_id() {
        Ok(id) => id,
        Err(e) => return json_error(&e, 500),
    };
    let ext = image_ext_for_content_type(sniffed_type);
    let r2_key = format!("posts/{post_id}/{id}.{ext}");
    let size_bytes = bytes.len() as i64;
    let created_at = now_ms();

    let r2 = bucket(&ctx)?;
    let http_metadata = HttpMetadata {
        content_type: Some(sniffed_type.to_string()),
        ..Default::default()
    };

    r2.put(&r2_key, Data::Bytes(bytes))
        .http_metadata(http_metadata)
        .execute()
        .await?;

    let insert_res = d1
        .prepare(
            "INSERT INTO post_images (id, post_id, r2_key, content_type, size_bytes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind_refs(&[
            D1Type::Text(&id),
            D1Type::Integer(post_id as i32),
            D1Type::Text(&r2_key),
            D1Type::Text(sniffed_type),
            D1Type::Integer(size_bytes as i32),
            D1Type::Real(created_at as f64),
        ])?
        .run()
        .await;

    if insert_res.is_err() {
        let _ = r2.delete(&r2_key).await;
        return json_error("Failed to save image metadata", 500);
    }

    let image = PostImage {
        url: format!("/api/images/{id}"),
        id,
        content_type: sniffed_type.to_string(),
        size_bytes,
        created_at,
    };

    Ok(Response::from_json(&image)?.with_status(201))
}

async fn delete_post_image(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let post_id = match parse_id(&ctx) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let Some(image_id) = ctx.param("image_id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return json_error("Missing image_id parameter", 400);
    };

    let Some(owner_token) = extract_owner_token(&req) else {
        return json_error("Missing owner token (X-Owner-Token header)", 401);
    };

    let d1 = db(&ctx)?;
    if let Some(resp) = verify_post_owner(&d1, post_id, &owner_token).await? {
        return Ok(resp);
    }

    let row: Option<PostImageRow> = d1
        .prepare(
            "SELECT id, post_id, r2_key, content_type, size_bytes, created_at
             FROM post_images WHERE id = ?1 AND post_id = ?2",
        )
        .bind_refs(&[D1Type::Text(&image_id), D1Type::Integer(post_id as i32)])?
        .first(None)
        .await?;

    let Some(row) = row else {
        return json_error("Image not found", 404);
    };

    d1.prepare("DELETE FROM post_images WHERE id = ?1 AND post_id = ?2")
        .bind_refs(&[D1Type::Text(&image_id), D1Type::Integer(post_id as i32)])?
        .run()
        .await?;

    let r2 = bucket(&ctx)?;
    let _ = r2.delete(&row.r2_key).await;

    Response::from_json(&ApiMessage {
        message: format!("Image {image_id} deleted"),
    })
}

async fn get_image(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let Some(image_id) = ctx.param("id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return json_error("Missing id parameter", 400);
    };

    let d1 = db(&ctx)?;
    let row: Option<PostImageRow> = d1
        .prepare(
            "SELECT pi.id, pi.post_id, pi.r2_key, pi.content_type, pi.size_bytes, pi.created_at
             FROM post_images pi
             INNER JOIN posts p ON p.id = pi.post_id
             WHERE pi.id = ?1 AND p.removed_at IS NULL",
        )
        .bind_refs(&[D1Type::Text(&image_id)])?
        .first(None)
        .await?;

    let Some(row) = row else {
        return json_error("Image not found", 404);
    };

    let r2 = bucket(&ctx)?;
    let Some(obj) = r2.get(&row.r2_key).execute().await? else {
        return json_error("Image not found", 404);
    };

    let Some(body) = obj.body() else {
        return json_error("Image not found", 404);
    };

    let mut res = Response::from_body(body.response_body()?)?;
    let headers = res.headers_mut();
    headers.set("Content-Type", &row.content_type)?;
    headers.set("Cache-Control", "public, max-age=86400")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// Feedback handler
// ---------------------------------------------------------------------------

const MAX_FEEDBACK_CHARS: usize = 2000;

#[derive(Debug, Serialize, Deserialize)]
struct Feedback {
    id: i64,
    description: String,
    #[serde(rename(serialize = "createdAt"))]
    created_at: i64,
}

#[derive(Debug, Deserialize)]
struct CreateFeedback {
    description: String,
}

fn validate_feedback_description(raw: &str) -> std::result::Result<String, String> {
    let description = raw.trim();
    if description.is_empty() {
        return Err("Field 'description' is required".into());
    }
    if description.chars().count() > MAX_FEEDBACK_CHARS {
        return Err(format!(
            "Field 'description' must be <= {MAX_FEEDBACK_CHARS} characters"
        ));
    }
    Ok(description.to_string())
}

async fn create_feedback(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body: CreateFeedback = match req.json().await {
        Ok(body) => body,
        Err(_) => return json_error("Invalid JSON body", 400),
    };

    let description = match validate_feedback_description(&body.description) {
        Ok(d) => d,
        Err(msg) => return json_error(&msg, 400),
    };

    let created_at = now_ms();
    let d1 = db(&ctx)?;
    let row: Option<Feedback> = d1
        .prepare(
            "INSERT INTO feedback (description, created_at)
             VALUES (?1, ?2)
             RETURNING id, description, created_at",
        )
        .bind_refs(&[
            D1Type::Text(&description),
            D1Type::Real(created_at as f64),
        ])?
        .first(None)
        .await?;

    match row {
        Some(feedback) => Ok(Response::from_json(&feedback)?.with_status(201)),
        None => json_error("Failed to save feedback", 500),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_supported_image_headers() {
        assert_eq!(
            sniff_image_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_image_content_type(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("image/png")
        );
        assert_eq!(
            sniff_image_content_type(b"RIFF\x00\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(
            sniff_image_content_type(b"\x00\x00\x00\x18ftypavif"),
            Some("image/avif")
        );
        assert_eq!(
            sniff_image_content_type(b"\x00\x00\x00\x18ftypavis"),
            Some("image/avif")
        );
    }

    #[test]
    fn reject_unsupported_headers() {
        assert_eq!(sniff_image_content_type(b"%PDF-1.7"), None);
        assert_eq!(sniff_image_content_type(b"<svg></svg>"), None);
        assert_eq!(sniff_image_content_type(&[0xFF, 0xD8]), None);
    }

    #[test]
    fn content_type_allowlist_and_extensions() {
        assert!(allowed_image_content_type("image/jpeg"));
        assert!(allowed_image_content_type("image/png"));
        assert!(allowed_image_content_type("image/webp"));
        assert!(allowed_image_content_type("image/avif"));
        assert!(!allowed_image_content_type("image/svg+xml"));
        assert!(!allowed_image_content_type("application/pdf"));

        assert_eq!(image_ext_for_content_type("image/jpeg"), "jpg");
        assert_eq!(image_ext_for_content_type("image/png"), "png");
        assert_eq!(image_ext_for_content_type("image/webp"), "webp");
        assert_eq!(image_ext_for_content_type("image/avif"), "avif");
    }

    #[test]
    fn feedback_description_validation() {
        assert_eq!(
            validate_feedback_description("  Muy útil la app  ").unwrap(),
            "Muy útil la app"
        );
        assert!(validate_feedback_description("   ").is_err());
        let too_long = "a".repeat(MAX_FEEDBACK_CHARS + 1);
        assert!(validate_feedback_description(&too_long).is_err());

        let row: Feedback =
            serde_json::from_str(r#"{"id":1,"description":"ok","created_at":123}"#).unwrap();
        let json = serde_json::to_string(&row).unwrap();
        assert!(json.contains(r#""createdAt":123"#));
    }
}
