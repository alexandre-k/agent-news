//! Admins, admin codes, guest passes, OAuth clients/grants, members, allowances, and agent charges.

use super::{Charge, Db, Member, Result, e};
use serde_json::{Value, json};

const CHARGE: &str = "hash, invoice, challenge, caller, kind, uses, ends, paid_at IS NOT NULL";

fn charge(r: &tokio_postgres::Row) -> Charge {
    let uses: i32 = r.get(5);
    Charge { hash: r.get(0), invoice: r.get(1), challenge: r.get(2), caller: r.get(3), item: r.get(4), uses: u32::try_from(uses).unwrap_or(0), ends: r.get(6), paid: r.get(7) }
}

impl Db {
    // ── admins ─────────────────────────────────────────────────────────────────

    pub async fn is_admin(&self, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT 1 FROM admins WHERE subject = $1", &[&subject]).await.map_err(e)?.is_some())
    }

    // ── verified domain handles ───────────────────────────────────────────────

    pub async fn handle_of(&self, subject: &str) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT handle FROM member_handles WHERE subject = $1", &[&subject])
            .await
            .map_err(e)?
            .map(|r| r.get(0)))
    }

    /// Store a verified domain handle for `subject`. Returns false if another account owns it.
    pub async fn set_handle(&self, subject: &str, handle: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "INSERT INTO member_handles (subject, handle, verified_at, last_checked)
                 VALUES ($1, $2, $3, $3)
                 ON CONFLICT (subject) DO UPDATE SET handle = EXCLUDED.handle, verified_at = EXCLUDED.verified_at, last_checked = EXCLUDED.last_checked
                 WHERE NOT EXISTS (SELECT 1 FROM member_handles m WHERE m.handle = EXCLUDED.handle AND m.subject <> EXCLUDED.subject)",
                &[&subject, &handle, &now],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn delete_handle(&self, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.execute("DELETE FROM member_handles WHERE subject = $1", &[&subject]).await.map_err(e)? == 1)
    }

    /// Public display handle: verified domain handle if set, else the readable two-word handle.
    pub async fn display_handle(&self, subject: &str) -> String {
        if let Ok(Some(h)) = self.handle_of(subject).await {
            return h;
        }
        crate::util::member_name(subject)
    }

    /// (subject, added, added_by), oldest first.
    pub async fn admins(&self) -> Result<Vec<(String, i64, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT subject, added, added_by FROM admins ORDER BY added, subject", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    pub async fn add_admin(&self, subject: &str, by: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("INSERT INTO admins (subject, added, added_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING", &[&subject, &now, &by])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Remove an admin, never the last one, so the site always keeps one.
    pub async fn remove_admin(&self, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM admins WHERE subject = $1 AND (SELECT COUNT(*) FROM admins) > 1", &[&subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn add_admin_code(&self, hash: &str, expires: i64, by: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM admin_codes WHERE expires <= $1", &[&now]).await.map_err(e)?;
        c.execute("INSERT INTO admin_codes (hash, expires, made_by) VALUES ($1, $2, $3)", &[&hash, &expires, &by])
            .await
            .map_err(e)?;
        Ok(())
    }

    /// Use up a code: true once, for a code that exists and has not expired.
    /// Returns who made it.
    pub async fn claim_admin_code(&self, hash: &str, now: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("DELETE FROM admin_codes WHERE hash = $1 AND expires > $2 RETURNING made_by", &[&hash, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| r.get(0)))
    }

    // ── guest passes and the site owner (src/access.rs) ───────────────────────────

    pub async fn add_pass(&self, hash: &str, subject: &str, label: &str, expires: i64, by: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO passes (hash, subject, label, expires, made_by, created) VALUES ($1,$2,$3,$4,$5,$6)",
            &[&hash, &subject, &label, &expires, &by, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// The subject and end of a pass that has not expired.
    pub async fn pass_by_hash(&self, hash: &str, now: i64) -> Result<Option<(String, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT subject, expires FROM passes WHERE hash = $1 AND expires > $2", &[&hash, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    /// Whether the pass behind `subject` is still live (not expired or revoked).
    pub async fn pass_live(&self, subject: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT 1 FROM passes WHERE subject = $1 AND expires > $2", &[&subject, &now])
            .await
            .map_err(e)?;
        Ok(r.is_some())
    }

    /// Every pass, newest first: (subject, label, expires, made_by, created).
    pub async fn passes(&self) -> Result<Vec<(String, String, i64, String, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT subject, label, expires, made_by, created FROM passes ORDER BY created DESC", &[])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4))).collect())
    }

    pub async fn active_passes(&self, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_one("SELECT COUNT(*) FROM passes WHERE expires > $1", &[&now]).await.map_err(e)?.get(0))
    }

    /// End a pass now, and the membership that came with it.
    pub async fn revoke_pass(&self, subject: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("UPDATE passes SET expires = LEAST(expires, $2) WHERE subject = $1", &[&subject, &now])
            .await
            .map_err(e)?;
        c.execute("UPDATE members SET paid_until = LEAST(paid_until, $2), auto_renew = FALSE WHERE subject = $1", &[&subject, &now])
            .await
            .map_err(e)?;
        Ok(n > 0)
    }

    /// A membership that needs no charge (the owner, a guest pass): it lasts at
    /// least until `until`, and never renews itself.
    pub async fn grant_member(&self, subject: &str, plan: &str, until: i64, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO members (subject, plan, paid_until, auto_renew, created) VALUES ($1,$2,$3,FALSE,$4)
             ON CONFLICT (subject) DO UPDATE SET plan = EXCLUDED.plan, auto_renew = FALSE,
               paid_until = GREATEST(members.paid_until, EXCLUDED.paid_until)",
            &[&subject, &plan, &until, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }


    // ── OAuth (src/oauth.rs) ─────────────────────────────────────────────────────

    pub async fn oauth_client_add(&self, id: &str, name: &str, redirect_uris: &Value, secret_hash: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO oauth_clients (id, name, redirect_uris, secret_hash, created) VALUES ($1, $2, $3, $4, $5)",
            &[&id, &name, redirect_uris, &secret_hash, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// (name, redirect_uris, secret_hash)
    pub async fn oauth_client(&self, id: &str) -> Result<Option<(String, Vec<String>, Option<String>)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt("SELECT name, redirect_uris, secret_hash FROM oauth_clients WHERE id = $1", &[&id]).await.map_err(e)?;
        Ok(r.map(|r| {
            let uris: Value = r.get(1);
            let uris = uris.as_array().into_iter().flatten().filter_map(|u| u.as_str().map(String::from)).collect();
            (r.get(0), uris, r.get(2))
        }))
    }

    /// Clients registered more than a day ago that never got a grant.
    pub async fn oauth_prune(&self, now: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM oauth_grants WHERE expires < $1", &[&now]).await.map_err(e)?;
        c.execute(
            "DELETE FROM oauth_clients cl WHERE created < $1 AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = cl.id)",
            &[&(now - 86_400)],
        )
        .await
        .map_err(e)
    }

    pub async fn oauth_grant_add(&self, id: &str, client_id: &str, subject: &str, now: i64, expires: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO oauth_grants (id, client_id, subject, gen, created, used, expires) VALUES ($1, $2, $3, 0, $4, $4, $5)",
            &[&id, &client_id, &subject, &now, &expires],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// (client_id, subject, gen) of a grant that has not expired.
    pub async fn oauth_grant(&self, id: &str, now: i64) -> Result<Option<(String, String, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT client_id, subject, gen FROM oauth_grants WHERE id = $1 AND expires > $2", &[&id, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1), r.get(2))))
    }

    /// Moves a grant to its next refresh token, only from generation `gen`: false when
    /// another refresh got there first (the old token was used twice).
    pub async fn oauth_grant_turn(&self, id: &str, generation: i32, now: i64, expires: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "UPDATE oauth_grants SET gen = gen + 1, used = $3, expires = $4 WHERE id = $1 AND gen = $2",
                &[&id, &generation, &now, &expires],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn oauth_grant_delete(&self, id: &str, subject: Option<&str>) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = match subject {
            Some(s) => c.execute("DELETE FROM oauth_grants WHERE id = $1 AND subject = $2", &[&id, &s]).await,
            None => c.execute("DELETE FROM oauth_grants WHERE id = $1", &[&id]).await,
        }
        .map_err(e)?;
        Ok(n > 0)
    }

    /// A member's connected apps: (grant id, client name, created, last used).
    pub async fn oauth_grants_of(&self, subject: &str, now: i64) -> Result<Vec<(String, String, i64, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT g.id, cl.name, g.created, g.used FROM oauth_grants g JOIN oauth_clients cl ON cl.id = g.client_id
                 WHERE g.subject = $1 AND g.expires > $2 ORDER BY g.used DESC LIMIT 50",
                &[&subject, &now],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect())
    }


    // ── members ────────────────────────────────────────────────────────────────

    pub async fn member(&self, subject: &str) -> Result<Option<Member>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT plan, paid_until, auto_renew FROM members WHERE subject = $1", &[&subject])
            .await
            .map_err(e)?;
        Ok(r.map(|r| Member {
            plan: r.get(0),
            paid_until: r.get(1),
            auto_renew: r.get(2),
        }))
    }

    /// Extend a membership after a successful charge: from now if it lapsed,
    /// from its end otherwise.
    pub async fn extend_member(&self, subject: &str, plan: &str, secs: i64, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO members (subject, plan, paid_until, auto_renew, created) VALUES ($1,$2,$3::BIGINT + $4::BIGINT,TRUE,$3)
                 ON CONFLICT (subject) DO UPDATE SET plan = EXCLUDED.plan, auto_renew = TRUE,
                   paid_until = GREATEST(members.paid_until, $3::BIGINT) + $4::BIGINT
                 RETURNING paid_until",
                &[&subject, &plan, &now, &secs],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn set_auto_renew(&self, subject: &str, on: bool) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("UPDATE members SET auto_renew = $2 WHERE subject = $1", &[&subject, &on])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Lock a lapsed, auto-renewing membership for renewal; the renewal happens in
    /// `f` (a billing charge) while the row is locked, so two requests cannot both
    /// charge. Returns the new paid_until, or None when nothing was due.
    pub async fn renew_if_due<F, Fut>(&self, subject: &str, now: i64, period: impl Fn(&str) -> (i64, i64), f: F) -> Result<Option<i64>>
    where
        F: FnOnce(i64) -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let mut c = self.pool.get().await.map_err(e)?;
        let tx = c.transaction().await.map_err(e)?;
        let Some(r) = tx
            .query_opt(
                "SELECT plan, paid_until, auto_renew FROM members WHERE subject = $1 FOR UPDATE",
                &[&subject],
            )
            .await
            .map_err(e)?
        else {
            return Ok(None);
        };
        let (plan, paid_until, auto): (String, i64, bool) = (r.get(0), r.get(1), r.get(2));
        // Renew only memberships that lapsed less than 30 days ago.
        if !auto || paid_until > now || paid_until < now - 30 * 86_400 {
            return Ok(None);
        }
        let (price, secs) = period(&plan);
        if !f(price).await {
            tx.execute("UPDATE members SET auto_renew = FALSE WHERE subject = $1", &[&subject])
                .await
                .map_err(e)?;
            tx.commit().await.map_err(e)?;
            return Ok(None);
        }
        let until = now + secs;
        tx.execute("UPDATE members SET paid_until = $2 WHERE subject = $1", &[&subject, &until])
            .await
            .map_err(e)?;
        tx.commit().await.map_err(e)?;
        Ok(Some(until))
    }

    /// Count one use against this month's allowance. False when it is used up.
    pub async fn use_allowance(&self, subject: &str, period: &str, kind: &str, limit: i32) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "INSERT INTO usage (subject, period, kind, n) VALUES ($1,$2,$3,1)
                 ON CONFLICT (subject, period, kind) DO UPDATE SET n = usage.n + 1 WHERE usage.n < $4
                 RETURNING n",
                &[&subject, &period, &kind, &limit],
            )
            .await
            .map_err(e)?;
        Ok(r.is_some_and(|r| r.get::<_, i32>(0) <= limit))
    }

    pub async fn refund_allowance(&self, subject: &str, period: &str, kind: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE usage SET n = n - 1 WHERE subject = $1 AND period = $2 AND kind = $3 AND n > 0",
            &[&subject, &period, &kind],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Keep a tip by its payment hash; false when it was there already, so it counts once.
    pub async fn tip_claim(&self, hash: &str, network: &str, sats: u64, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let sats = i64::try_from(sats).map_err(e)?;
        let n = c
            .execute("INSERT INTO x402_tips (network, hash, sats, paid_at) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING", &[&network, &hash, &sats, &now])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Atomically claim a payment proof key for `ttl_secs`; false when already claimed and unexpired.
    pub async fn replay_claim(&self, proof_key: &str, ttl_secs: i64, receipt: &serde_json::Value, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let expires_at = now.saturating_add(ttl_secs.max(1));
        let n = c
            .execute(
                "INSERT INTO payment_replays (proof_key, receipt, expires_at) VALUES ($1, $2, $3) \
                 ON CONFLICT (proof_key) DO UPDATE SET receipt = EXCLUDED.receipt, expires_at = EXCLUDED.expires_at \
                 WHERE payment_replays.expires_at <= $4",
                &[&proof_key, receipt, &expires_at, &now],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Retrieve a previously stored unexpired payment receipt for `proof_key`.
    pub async fn replay_get(&self, proof_key: &str, now: i64) -> Result<Option<serde_json::Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "SELECT receipt FROM payment_replays WHERE proof_key = $1 AND expires_at > $2",
                &[&proof_key, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|row| row.get(0)))
    }

    /// How many tips came on a network, and their sum in satoshis.
    #[cfg(test)]
    pub async fn tips_total(&self, network: &str) -> Result<(i64, i64)> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_one("SELECT count(*), COALESCE(sum(sats), 0)::bigint FROM x402_tips WHERE network = $1", &[&network]).await.map_err(e)?;
        Ok((r.get(0), r.get(1)))
    }

    /// Overview of Lightning tips stored in `x402_tips` for the admin panel.
    pub async fn tips_overview(&self, limit: i64) -> Result<(i64, i64, Vec<(String, String, i64, i64)>)> {
        let c = self.pool.get().await.map_err(e)?;
        let sum = c
            .query_one("SELECT count(*), COALESCE(sum(sats), 0)::bigint FROM x402_tips", &[])
            .await
            .map_err(e)?;
        let rows = c
            .query(
                "SELECT network, hash, sats, paid_at FROM x402_tips ORDER BY paid_at DESC LIMIT $1",
                &[&limit],
            )
            .await
            .map_err(e)?;
        let recent = rows
            .into_iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect();
        Ok((sum.get(0), sum.get(1), recent))
    }

    /// Keep what an agent was asked to pay, and forget what is long over.
    pub async fn charge_add(&self, ch: &Charge, kind: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM agent_charges WHERE (paid_at IS NULL AND created < $1::bigint - 7 * 86400) OR (paid_at IS NOT NULL AND until < $1::bigint - 90 * 86400)", &[&now])
            .await
            .map_err(e)?;
        c.execute(
            "INSERT INTO agent_charges (hash, caller, kind, invoice, challenge, created, ends, uses) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            &[&ch.hash, &ch.caller, &kind, &ch.invoice, &ch.challenge, &now, &ch.ends, &i32::try_from(ch.uses).unwrap_or(i32::MAX)],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    pub async fn charge(&self, hash: &str) -> Result<Option<Charge>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt(&format!("SELECT {CHARGE} FROM agent_charges WHERE hash = $1"), &[&hash]).await.map_err(e)?;
        Ok(r.as_ref().map(charge))
    }

    /// A caller's unpaid charges of the last seven days, newest first.
    pub async fn charges_open(&self, caller: &str, kind: &str) -> Result<Vec<Charge>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(&format!("SELECT {CHARGE} FROM agent_charges WHERE caller = $1 AND kind = $2 AND paid_at IS NULL ORDER BY created DESC LIMIT 3"), &[&caller, &kind])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(charge).collect())
    }

    /// Mark a charge paid; false when it already was, so one payment counts once.
    pub async fn charge_paid(&self, hash: &str, now: i64, until: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c.execute("UPDATE agent_charges SET paid_at = $2, until = $3 WHERE hash = $1 AND paid_at IS NULL", &[&hash, &now, &until]).await.map_err(e)?;
        Ok(n == 1)
    }

    /// Use up one call of what a caller paid for, or of the payment it names: the
    /// payment's hash and how many calls are left on it.
    pub async fn charge_use(&self, caller: &str, kind: &str, named: Option<&str>, now: i64) -> Result<Option<(String, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "UPDATE agent_charges SET uses = uses - 1 WHERE uses > 0 AND hash =
                   (SELECT hash FROM agent_charges WHERE kind = $2 AND paid_at IS NOT NULL AND until > $4 AND uses > 0 AND (caller = $1 OR hash = $3)
                    ORDER BY (hash = $3) DESC NULLS LAST, until LIMIT 1 FOR UPDATE)
                 RETURNING hash, uses",
                &[&caller, &kind, &named, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    /// Give back a call that failed.
    pub async fn charge_give_back(&self, hash: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_charges SET uses = uses + 1 WHERE hash = $1", &[&hash]).await.map_err(e)?;
        Ok(())
    }

    pub async fn usage(&self, subject: &str, period: &str) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT kind, n FROM usage WHERE subject = $1 AND period = $2", &[&subject, &period])
            .await
            .map_err(e)?;
        let mut m = serde_json::Map::new();
        for r in rows {
            m.insert(r.get::<_, String>(0), json!(r.get::<_, i32>(1)));
        }
        Ok(Value::Object(m))
    }

    /// Create a durable, caller-bound NUT-18 Cashu callback request, pruning expired rows.
    pub async fn cashu_callback_create(
        &self,
        id: &str,
        caller_id: &str,
        status_token_hash: &str,
        sats: u64,
        now: i64,
        ttl_secs: i64,
    ) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let sats = i64::try_from(sats).map_err(e)?;
        let expires_at = now.saturating_add(ttl_secs.max(1));
        c.execute("DELETE FROM cashu_callbacks WHERE expires_at <= $1", &[&now])
            .await
            .map_err(e)?;
        c.execute(
            "INSERT INTO cashu_callbacks (id, caller_id, status_token_hash, sats, status, expires_at, created_at) \
             VALUES ($1, $2, $3, $4, 'pending', $5, $6)",
            &[&id, &caller_id, &status_token_hash, &sats, &expires_at, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Atomically transition a pending Cashu callback to `settling` and return its required `sats`.
    pub async fn cashu_callback_begin_settle(&self, id: &str, now: i64) -> Result<Option<u64>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "UPDATE cashu_callbacks SET status = 'settling' \
                 WHERE id = $1 AND status = 'pending' AND expires_at > $2 \
                 RETURNING sats",
                &[&id, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.and_then(|row| u64::try_from(row.get::<_, i64>(0)).ok()))
    }

    /// Finish settlement of a `settling` Cashu callback (`paid` on success, or back to `pending` on retryable failure).
    pub async fn cashu_callback_finish_settle(
        &self,
        id: &str,
        paid: bool,
        now: i64,
        ttl_secs: i64,
    ) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let status = if paid { "paid" } else { "pending" };
        let expires_at = now.saturating_add(ttl_secs.max(1));
        let n = c
            .execute(
                "UPDATE cashu_callbacks SET status = $2, expires_at = GREATEST(expires_at, $3) \
                 WHERE id = $1 AND status = 'settling'",
                &[&id, &status, &expires_at],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Read a Cashu callback's state for `cashu_status` (returns `(status, caller_id, status_token_hash)`).
    pub async fn cashu_callback_get(
        &self,
        id: &str,
        now: i64,
    ) -> Result<Option<(String, String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "SELECT status, caller_id, status_token_hash FROM cashu_callbacks \
                 WHERE id = $1 AND expires_at > $2",
                &[&id, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|row| (row.get(0), row.get(1), row.get(2))))
    }

    /// Atomically redeem a paid Cashu callback for `caller_id` (`paid -> claimed`).
    pub async fn cashu_callback_redeem(&self, id: &str, caller_id: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "UPDATE cashu_callbacks SET status = 'claimed' \
                 WHERE id = $1 AND caller_id = $2 AND status = 'paid' AND expires_at > $3",
                &[&id, &caller_id, &now],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Redeem the oldest paid callback of `caller_id`, whichever it is (`paid -> claimed`).
    pub async fn cashu_callback_redeem_paid(&self, caller_id: &str, now: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "UPDATE cashu_callbacks SET status = 'claimed' WHERE id = (\
                   SELECT id FROM cashu_callbacks WHERE caller_id = $1 AND status = 'paid' AND expires_at > $2 \
                   ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id",
                &[&caller_id, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|row| row.get(0)))
    }

    /// Roll back a `claimed` callback to `paid` if the paid action failed due to a transient server error.
    pub async fn cashu_callback_unredeem(&self, id: &str, caller_id: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE cashu_callbacks SET status = 'paid' \
             WHERE id = $1 AND caller_id = $2 AND status = 'claimed'",
            &[&id, &caller_id],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Insert a pending NUT-04 Lightning mint quote or LUD-21 LNURL-pay callback row.
    #[allow(clippy::too_many_arguments)]
    pub async fn cashu_callback_create_ext(
        &self,
        id: &str,
        caller_id: &str,
        status_token_hash: &str,
        sats: u64,
        kind: &str,
        mint: Option<&str>,
        quote_id: Option<&str>,
        verify_url: Option<&str>,
        now: i64,
        ttl_secs: i64,
    ) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let sats = i64::try_from(sats).map_err(e)?;
        let expires_at = now.saturating_add(ttl_secs.max(1));
        c.execute("DELETE FROM cashu_callbacks WHERE expires_at <= $1", &[&now])
            .await
            .map_err(e)?;
        c.execute(
            "INSERT INTO cashu_callbacks \
             (id, caller_id, status_token_hash, sats, status, expires_at, created_at, kind, mint, quote_id, verify_url) \
             VALUES ($1, $2, $3, $4, 'pending', $5, $6, $7, $8, $9, $10)",
            &[&id, &caller_id, &status_token_hash, &sats, &expires_at, &now, &kind, &mint, &quote_id, &verify_url],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Read extended callback metadata for NUT-04 / LUD-21 status polling.
    pub async fn cashu_callback_get_ext(
        &self,
        id: &str,
        now: i64,
    ) -> Result<Option<(String, String, String, u64, String, Option<String>, Option<String>, Option<String>)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "SELECT status, caller_id, status_token_hash, sats, kind, mint, quote_id, verify_url \
                 FROM cashu_callbacks WHERE id = $1 AND expires_at > $2",
                &[&id, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|row| {
            let sats = u64::try_from(row.get::<_, i64>(3)).unwrap_or(0);
            (row.get(0), row.get(1), row.get(2), sats, row.get(4), row.get(5), row.get(6), row.get(7))
        }))
    }

}
