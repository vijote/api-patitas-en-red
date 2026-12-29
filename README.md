# Patitas en Red API

API REST en Rust para Cloudflare Workers, usando [`workers-rs`](https://github.com/cloudflare/workers-rs) y **Cloudflare D1** (SQLite).

## Requisitos

- [Rust](https://rustup.rs/) (stable)
- Target WebAssembly: `rustup target add wasm32-unknown-unknown`
- [Node.js](https://nodejs.org/) (para ejecutar Wrangler)
- Wrangler: `npx wrangler` (o `npm install -g wrangler`)

## Estructura

```text
.
├── Cargo.toml                  # Crate cdylib + worker (feature d1)
├── wrangler.toml               # Config del Worker + binding D1
├── migrations/
│   └── 0001_create_pets.sql    # Esquema de la tabla pets
├── src/
│   └── lib.rs                  # Router y handlers (CRUD con D1)
└── .gitignore
```

## Configurar D1

1. Crear la base de datos (una vez):

```bash
npx wrangler d1 create patitas-db
```

2. Copiá el `database_id` que devuelve el comando y reemplazá `TU_DATABASE_ID` en `wrangler.toml`:

```toml
[[d1_databases]]
binding = "DB"
database_name = "patitas-db"
database_id = "<tu-id-real>"
migrations_dir = "migrations"
```

3. Aplicar migraciones:

```bash
# Local (para wrangler dev)
npx wrangler d1 migrations apply patitas-db --local

# Remoto (producción)
npx wrangler d1 migrations apply patitas-db --remote
```

## Desarrollo local

```bash
npx wrangler dev
```

El servidor local quedará en la URL que indique Wrangler (por defecto `http://localhost:8787`).

## Endpoints

### Avisos (posts)

| M?todo | Ruta              | Descripci?n |
|--------|-------------------|-------------|
| GET    | /api/posts      | Listar avisos vigentes (no borrados/resueltos). Orden: urgentes primero, luego m?s recientes. |
| GET    | /api/posts/:id  | Obtener un aviso vigente por ID (?til para /?a=<id>). |
| POST   | /api/posts      | Crear un aviso. Devuelve el aviso creado + ownerToken (guardarlo: se entrega una sola vez). |
| DELETE | /api/posts/:id  | Baja l?gica (soft delete). Requiere token de due?o. |

Notas:
- DELETE exige el token de due?o en X-Owner-Token (tambi?n acepta Authorization: Bearer <token> o ?token=).
- Para marcar como resuelto: DELETE /api/posts/:id?reason=resolved (con el mismo token). Por defecto la raz?n es deleted_by_owner.
- Los avisos dados de baja se purgan definitivamente por un cron cada hora (registros con 
emoved_at de m?s de 24 h).

### Mascotas (sample)

| M?todo | Ruta               | Descripci?n                  |
|--------|--------------------|------------------------------|
| GET    | /health          | Health check                 |
| GET    | /api/v1/pets     | Listar mascotas              |
| GET    | /api/v1/pets/:id | Obtener una mascota por ID   |
| POST   | /api/v1/pets     | Crear una mascota            |
| PUT    | /api/v1/pets/:id | Actualizar una mascota       |
| DELETE | /api/v1/pets/:id | Eliminar una mascota         |

### Ejemplos (posts)

`ash
# Listar avisos vigentes
curl http://localhost:8787/api/posts

# Crear aviso (guarda ownerToken de la respuesta)
curl -X POST http://localhost:8787/api/posts \
  -H "Content-Type: application/json" \
  -d '{
    "name": "Ana",
    "kind": "need",
    "category": "rescate",
    "title": "Gatita lastimada en la plaza",
    "details": "Est? asustada, cerca de los juegos.",
    "zone": "Resistencia",
    "lat": -27.451,
    "lng": -58.986,
    "contact": "+54 362 000-0000",
    "urgent": true
  }'

# Obtener por ID (deep link /?a=1)
curl http://localhost:8787/api/posts/1

# Marcar como resuelto (requiere ownerToken)
curl -X DELETE "http://localhost:8787/api/posts/1?reason=resolved" \
  -H "X-Owner-Token: <ownerToken>"

# Borrar mi aviso
curl -X DELETE http://localhost:8787/api/posts/1 \
  -H "X-Owner-Token: <ownerToken>"
`

### Ejemplos (pets)

`ash
# Health check
curl http://localhost:8787/health

# Listar
curl http://localhost:8787/api/v1/pets

# Crear
curl -X POST http://localhost:8787/api/v1/pets \
  -H "Content-Type: application/json" \
  -d '{"name":"Luna","species":"dog","age":3,"adopted":false}'

# Obtener por ID
curl http://localhost:8787/api/v1/pets/1

# Actualizar
curl -X PUT http://localhost:8787/api/v1/pets/1 \
  -H "Content-Type: application/json" \
  -d '{"adopted":true}'

# Eliminar
curl -X DELETE http://localhost:8787/api/v1/pets/1
`

## Deploy

```bash
npx wrangler login
npx wrangler d1 migrations apply patitas-db --remote
npx wrangler deploy
```

> Asegurate de haber reemplazado `database_id` en `wrangler.toml` por el ID real de tu base D1.

## Notas

- `adopted` se guarda como entero en SQLite (`0`/`1`) y la API lo expone como `0`/`1`.
- El binding D1 se llama `DB` (ver `wrangler.toml` y `src/lib.rs`).
- Para ver logs en vivo: `npx wrangler tail`.
