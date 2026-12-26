-- name: AuthorsByParent :many
SELECT src.ordinal::bigint AS parent, u.id, u.email, u.name, u.role
FROM unnest(sqlc.arg(ids)::uuid[]) WITH ORDINALITY AS src(id, ordinal)
JOIN "user" AS u ON u.id = src.id ORDER BY src.ordinal;
