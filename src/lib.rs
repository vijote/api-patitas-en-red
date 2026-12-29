use serde::{Deserialize, Serialize};
use worker::d1::D1Type;
use worker::*;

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
    headers.set("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, OPTIONS")?;
    headers.set(
        "Access-Control-Allow-Headers",
        "Content-Type, Authorization",
    )?;
    headers.set("Access-Control-Max-Age", "86400")?;
    Ok(res)
}

fn db(ctx: &RouteContext<()>) -> Result<D1Database> {
    ctx.env.d1("DB")
}

fn parse_id(ctx: &RouteContext<()>) -> std::result::Result<i64, Result<Response>> {
    let raw = ctx.param("id").ok_or_else(|| json_error("Missing id parameter", 400))?;
    raw.parse::<i64>()
        .map_err(|_| json_error("Invalid id parameter", 400))
}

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
        // Pets - REST endpoints
        .get_async("/api/v1/pets", list_pets)
        .get_async("/api/v1/pets/:id", get_pet)
        .post_async("/api/v1/pets", create_pet)
        .put_async("/api/v1/pets/:id", update_pet)
        .delete_async("/api/v1/pets/:id", delete_pet)
        // CORS preflight
        .options("/*catchall", |_, _| Response::empty())
        // Fallback
        .or_else_any_method_async("/*catchall", |_, _| async move {
            json_error("Not Found", 404)
        })
        .run(req, env)
        .await?;

    with_cors(response)
}

// --- Handlers ---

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

    // Load existing record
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
