-- name: FindByID :one
SELECT id, email, name FROM "user" WHERE id = $1;

-- name: FindPage :many
SELECT id, email, name FROM "user" ORDER BY id LIMIT 100;

-- name: InsertUser :one
INSERT INTO "user" (id, email, name) VALUES ($1,$2,$3) RETURNING id,email,name;

-- name: InsertUsers :many
INSERT INTO "user" (id,email,name)
SELECT unnest(sqlc.arg(ids)::uuid[]), unnest(sqlc.arg(emails)::text[]), unnest(sqlc.arg(names)::text[])
RETURNING id,email,name;

-- name: UpdateUser :one
UPDATE "user" SET name=$2 WHERE id=$1 RETURNING id,email,name;

-- name: DeleteUser :execrows
DELETE FROM "user" WHERE id=$1;
