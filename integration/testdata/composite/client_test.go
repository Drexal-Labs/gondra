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

func TestAdvancedValuesAndRelations(t *testing.T) {
	ctx := t.Context()
	c, err := Open(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	m, err := c.Metric.Upsert().ByTeamAndSlug(3, "go").SetTags([]string{"go", "pg"}).SetData([]byte(`{"pg":true}`)).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	key := MetricKey{Team: m.Team, Slug: m.Slug}
	if _, err := c.Metric.Update(key).IncrementTotal(9).Save(ctx); err != nil {
		t.Fatal(err)
	}
	filter := MetricWhere.And(MetricWhere.TagsContains([]string{"pg"}), MetricWhere.TagsOverlaps([]string{"go"}), MetricWhere.TagsContainedBy([]string{"go", "pg", "x"}), MetricWhere.DataHasKey("pg"), MetricWhere.DataContains([]byte(`{"pg":true}`)))
	n, err := c.Metric.UpdateMany(filter).DecrementTotal(2).Save(ctx)
	if err != nil || n != 1 {
		t.Fatalf("atomic filtered update: %d %v", n, err)
	}
	sum, err := c.Metric.Aggregate(filter).SumTotal(ctx)
	if err != nil || sum == nil || *sum != 7 {
		t.Fatalf("sum: %v %v", sum, err)
	}
	avg, err := c.Metric.Aggregate(filter).AvgTotal(ctx)
	if err != nil || avg == nil || !avg.Valid {
		t.Fatalf("average: %v %v", avg, err)
	}
	low, err := c.Metric.Aggregate().MinTotal(ctx)
	if err != nil || low == nil || *low != 7 {
		t.Fatalf("minimum: %v %v", low, err)
	}
	high, err := c.Metric.Aggregate().MaxTotal(ctx)
	if err != nil || high == nil || *high != 7 {
		t.Fatalf("maximum: %v %v", high, err)
	}
	if _, err = c.Metric.Delete(ctx, key); err != nil {
		t.Fatal(err)
	}
	w, err := c.Writer.Create().SetID("w").CreateCircles(c.Circle.Create().SetID("a")).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	circle, err := c.Circle.Create().SetID("b").Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := c.Writer.LinkCircles(ctx, w, circle); err != nil {
		t.Fatal(err)
	}
	found, err := c.Writer.Query().Where(WriterWhere.HasCircles(CircleWhere.IDEQ("b"))).WithCircles().First(ctx)
	if err != nil || len(found.Circles) != 2 {
		t.Fatalf("many-to-many load: %+v, %v", found, err)
	}
	if err := c.Circle.LoadWriters(ctx, circle); err != nil || len(circle.Writers) != 1 {
		t.Fatalf("inverse load: %v", err)
	}
	if err := c.Writer.UnlinkCircles(ctx, w, circle); err != nil {
		t.Fatal(err)
	}
	if ok, err := c.Circle.Exists(ctx, CircleWhere.IDEQ("b"), CircleWhere.HasWriters()); err != nil || ok {
		t.Fatalf("unlink: %v %v", ok, err)
	}

	_, err = c.Writer.Update("w").UpdateCircles(func(update *CircleUpdateMany) { update.SetDescription("active") }).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if n, err := c.Circle.Count(ctx, CircleWhere.DescriptionEQ("active")); err != nil || n != 1 {
		t.Fatalf("scoped many-to-many update %d, %v", n, err)
	}
	_, err = c.Writer.Update("w").DeleteCircles().Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if n, err := c.Circle.Count(ctx); err != nil || n != 1 {
		t.Fatalf("scoped many-to-many delete %d, %v", n, err)
	}
	_, err = c.Remark.Create().SetID(1).CreateEditor(c.Writer.Create().SetID("guest")).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	unchanged, err := c.Remark.Update(1).DeleteEditor(WriterWhere.IDEQ("someone_else")).Save(ctx)
	if err != nil || unchanged.EditorID == nil {
		t.Fatalf("unmatched nested delete changed owner: %+v, %v", unchanged, err)
	}
	cleared, err := c.Remark.Update(1).DeleteEditor().Save(ctx)
	if err != nil || cleared.EditorID != nil {
		t.Fatalf("optional owner: %+v, %v", cleared, err)
	}
	if exists, err := c.Writer.Exists(ctx, WriterWhere.IDEQ("guest")); err != nil || exists {
		t.Fatalf("optional target: %v, %v", exists, err)
	}
}
