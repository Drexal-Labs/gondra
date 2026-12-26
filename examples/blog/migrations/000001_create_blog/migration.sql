CREATE TYPE "role" AS ENUM (E'MEMBER', E'ADMIN');
CREATE TABLE "post" (
    "author_id" uuid NOT NULL,
    "id" uuid NOT NULL DEFAULT gen_random_uuid(),
    "metadata" jsonb,
    "price" numeric,
    "published" boolean NOT NULL DEFAULT false,
    "tags" text[] NOT NULL,
    "title" text NOT NULL
);
CREATE TABLE "user" (
    "email" text NOT NULL,
    "id" uuid NOT NULL DEFAULT gen_random_uuid(),
    "name" text,
    "role" role NOT NULL DEFAULT 'MEMBER'::role
);
ALTER TABLE "post" ADD CONSTRAINT "post_pkey" PRIMARY KEY (id);
CREATE INDEX "post_author_id_published_idx" ON "post" USING btree (author_id, published);
ALTER TABLE "user" ADD CONSTRAINT "user_email_key" UNIQUE (email);
ALTER TABLE "user" ADD CONSTRAINT "user_pkey" PRIMARY KEY (id);
ALTER TABLE "post" ADD CONSTRAINT "post_author_fkey" FOREIGN KEY (author_id) REFERENCES "user"(id);
