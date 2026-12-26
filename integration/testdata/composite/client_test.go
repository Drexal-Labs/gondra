package db

import "testing"

func TestCompositeOperations(t *testing.T) {
	ctx := t.Context()
	client, err := Open(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	original, err := client.Account.Upsert().ByTenantAndEmail(7, "foo").SetRoles([]Role{RoleMember, RoleAdmin}).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(original.Roles) != 2 || original.Roles[1] != RoleAdmin {
		t.Fatalf("enum array: %+v", original.Roles)
	}
	updated, err := client.Account.Upsert().ByTenantAndEmail(7, "foo").SetRoles([]Role{RoleAdmin}).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if updated.ID != original.ID || len(updated.Roles) != 1 {
		t.Fatalf("compound upsert: %+v", updated)
	}
	found, err := client.Account.FindUnique().ByTenantAndEmail(ctx, 7, "foo")
	if err != nil || found.ID != original.ID {
		t.Fatalf("compound lookup: %+v, %v", found, err)
	}

	entry, err := client.Entry.Create().SetTenant(7).SetOwnerEmail("foo").Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err = client.Entry.LoadOwner(ctx, entry); err != nil {
		t.Fatal(err)
	}
	if entry.Owner == nil || entry.Owner.ID != found.ID {
		t.Fatalf("compound owner: %+v", entry.Owner)
	}
	if err = client.Account.LoadEntries(ctx, original, updated); err != nil {
		t.Fatal(err)
	}
	if len(original.Entries) != 1 || original.Entries[0].ID != entry.ID || len(updated.Entries) != 1 {
		t.Fatalf("compound inverse: %+v and %+v", original.Entries, updated.Entries)
	}
}
