use super::Schema;
use std::collections::HashMap;

impl Schema {
    /// Strongly connected components of the physical foreign-key graph. The two
    /// iterative traversals handle large schemas without consuming the call stack.
    pub fn foreign_key_cycles(&self) -> Vec<Vec<String>> {
        let positions = self
            .models
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.as_str(), i))
            .collect::<HashMap<_, _>>();
        let n = self.models.len();
        let mut edges = vec![Vec::new(); n];
        let mut reverse = vec![Vec::new(); n];
        for (from, model) in self.models.iter().enumerate() {
            for fk in model.relations.iter().filter(|r| !r.fields.is_empty()) {
                let to = positions[fk.target.as_str()];
                edges[from].push(to);
                reverse[to].push(from);
            }
        }
        let mut seen = vec![false; n];
        let mut order = Vec::with_capacity(n);
        for root in 0..n {
            if seen[root] {
                continue;
            }
            let mut stack = vec![(root, false)];
            while let Some((v, leaving)) = stack.pop() {
                if leaving {
                    order.push(v);
                } else if !std::mem::replace(&mut seen[v], true) {
                    stack.push((v, true));
                    stack.extend(edges[v].iter().map(|&w| (w, false)));
                }
            }
        }
        seen.fill(false);
        let mut cycles = Vec::new();
        for root in order.into_iter().rev() {
            if seen[root] {
                continue;
            }
            let mut stack = vec![root];
            let mut group = Vec::new();
            while let Some(v) = stack.pop() {
                if !std::mem::replace(&mut seen[v], true) {
                    group.push(self.models[v].name.clone());
                    stack.extend(&reverse[v]);
                }
            }
            if group.len() > 1 || edges[root].contains(&root) {
                group.sort();
                cycles.push(group);
            }
        }
        cycles.sort();
        cycles
    }
}
