CREATE TABLE "user" (
    "email" text NOT NULL,
    "id" uuid NOT NULL DEFAULT gen_random_uuid(),
    "name" text
);
ALTER TABLE "user" ADD CONSTRAINT "user_email_key" UNIQUE (email);
ALTER TABLE "user" ADD CONSTRAINT "user_pkey" PRIMARY KEY (id);
