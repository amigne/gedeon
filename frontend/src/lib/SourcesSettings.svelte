<script lang="ts">
	// Sources automatiques (F-02, F-03) : dossiers surveillés et boîtes IMAP.
	import { api, errorMessage } from './api';
	import { catalog } from './catalog.svelte';
	import { ask } from './dialog.svelte';
	import { formatDate, m } from './i18n';
	import Rich from './Rich.svelte';

	type Kind = 'folder' | 'imap';
	type After = 'move' | 'delete' | 'mark_read';
	interface Source {
		id: string;
		kind: Kind;
		name: string;
		enabled: boolean;
		settings: Record<string, unknown>;
		has_password: boolean;
		trusted_authserv_id: string | null;
		require_authenticated_sender: boolean;
		tag_ids: string[];
		interval_secs: number;
		run_requested: boolean;
		last_run_at: string | null;
		last_ok_at: string | null;
		last_error: string | null;
		last_report: { imported?: number; duplicates?: number; rejected?: number; ignored?: number; events?: string[] };
	}

	let sources = $state<Source[]>([]);
	let error = $state('');
	let notice = $state('');

	async function load() {
		try {
			sources = await api.get<Source[]>('/sources');
		} catch (e) {
			error = errorMessage(e);
		}
	}
	$effect(() => {
		load();
		const t = setInterval(load, 10000);
		return () => clearInterval(t);
	});

	type Form = {
		id: string | null;
		kind: Kind;
		name: string;
		enabled: boolean;
		interval_min: number;
		tag_ids: string[];
		path: string;
		host: string;
		port: number;
		username: string;
		password: string;
		has_password: boolean;
		mailbox: string;
		senders: string;
		after: After;
		move_to: string;
		keep_body: boolean;
		trusted_authserv_id: string;
		require_authenticated_sender: boolean;
	};
	let edit = $state<Form | null>(null);

	function open(s?: Source, kind: Kind = 'folder') {
		const st = (s?.settings ?? {}) as Record<string, never>;
		edit = {
			id: s?.id ?? null,
			kind: s?.kind ?? kind,
			name: s?.name ?? '',
			enabled: s?.enabled ?? true,
			interval_min: s ? Math.max(0.5, s.interval_secs / 60) : kind === 'folder' ? 1 : 5,
			tag_ids: [...(s?.tag_ids ?? [])],
			path: st.path ?? '',
			host: st.host ?? '',
			port: st.port ?? 993,
			username: st.username ?? '',
			password: '',
			has_password: s?.has_password ?? false,
			mailbox: st.mailbox ?? 'INBOX',
			senders: ((st.allowed_senders as string[] | undefined) ?? []).join('\n'),
			after: st.after ?? 'move',
			move_to: st.move_to ?? 'Gedeon',
			keep_body: st.keep_body ?? false,
			trusted_authserv_id: s?.trusted_authserv_id ?? '',
			require_authenticated_sender: s?.require_authenticated_sender ?? true
		};
	}

	/** Forms being saved: a second submission is ignored (#345). */
	const saving = new WeakSet<object>();
	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!edit || saving.has(edit)) return;
		const f = edit;
		const settings =
			f.kind === 'folder'
				? { path: f.path }
				: {
						host: f.host,
						port: Number(f.port),
						username: f.username,
						mailbox: f.mailbox,
						allowed_senders: f.senders.split(/[\s,;]+/).filter(Boolean),
						after: f.after,
						move_to: f.move_to,
						keep_body: f.keep_body
					};
		const body: Record<string, unknown> = {
			kind: f.kind,
			name: f.name,
			enabled: f.enabled,
			settings,
			tag_ids: f.tag_ids,
			interval_secs: Math.round(Number(f.interval_min) * 60)
		};
		if (f.kind === 'imap' && f.password) body.password = f.password;
		if (f.kind === 'imap') {
			body.trusted_authserv_id = f.trusted_authserv_id.trim() || null;
			body.require_authenticated_sender = f.require_authenticated_sender;
		}
		error = '';
		saving.add(f);
		try {
			if (f.id) await api.put(`/sources/${f.id}`, body);
			else await api.post('/sources', body);
			// Another form may be open by now: it stays.
			if (edit === f) edit = null;
			notice = m.sources_saved();
			await load();
		} catch (err) {
			error = errorMessage(err);
		} finally {
			saving.delete(f);
		}
	}

	async function runNow(s: Source) {
		try {
			await api.post(`/sources/${s.id}/run`);
			notice = m.sources_run_requested_notice({ name: s.name });
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	async function remove(s: Source) {
		const ok = await ask({
			title: m.sources_delete_title(),
			message: m.sources_delete_message({ name: s.name }),
			confirmLabel: m.common_delete(),
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/sources/${s.id}`);
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	function summary(s: Source): string {
		if (s.kind === 'folder') return m.sources_summary_folder({ path: String(s.settings.path ?? '') });
		return `${String(s.settings.username ?? '')} @ ${String(s.settings.host ?? '')} · ${String(s.settings.mailbox ?? '')}`;
	}
	function every(secs: number): string {
		if (secs < 120) return m.sources_every_seconds({ n: secs });
		if (secs < 7200) return m.sources_every_minutes({ n: Math.round(secs / 60) });
		return m.sources_every_hours({ n: Math.round(secs / 3600) });
	}
	function counts(r: Source['last_report']): string {
		const parts = [
			r.imported ? m.sources_count_imported({ n: r.imported }) : '',
			r.duplicates ? m.sources_count_duplicates({ n: r.duplicates }) : '',
			r.rejected ? m.sources_count_rejected({ n: r.rejected }) : '',
			r.ignored ? m.sources_count_ignored({ n: r.ignored }) : ''
		].filter(Boolean);
		return parts.length ? parts.join(', ') : m.sources_nothing_new();
	}
</script>

<p class="muted">
	<Rich text={m.sources_intro()} />
</p>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if edit}
	<form class="card" onsubmit={save}>
		<h2>{edit.id ? m.sources_edit_title() : edit.kind === 'folder' ? m.sources_new_folder() : m.sources_new_mailbox()}</h2>
		<div class="grid2">
			<label>{m.common_name()} <input bind:value={edit.name} required maxlength="100" placeholder={m.sources_name_placeholder()} /></label>
			<label
				>{m.sources_interval()}
				<input type="number" min="0.5" max="1440" step="0.5" bind:value={edit.interval_min} required />
			</label>
		</div>
		{#if edit.kind === 'folder'}
			<label
				>{m.sources_path()}
				<input bind:value={edit.path} required maxlength="200" placeholder={m.sources_path_placeholder()} />
			</label>
			<p class="muted small">
				<Rich text={m.sources_folder_help()} />
			</p>
		{:else}
			<div class="grid2">
				<label>{m.sources_imap_server()} <input bind:value={edit.host} required maxlength="253" placeholder={m.sources_host_placeholder()} /></label>
				<label>{m.sources_port()} <input type="number" min="1" max="65535" bind:value={edit.port} required /></label>
			</div>
			<div class="grid2">
				<label>{m.login_username()} <input bind:value={edit.username} required maxlength="200" autocomplete="off" /></label>
				<label
					>{m.common_password()} {edit.has_password ? m.sources_password_keep() : ''}
					<input
						type="password"
						bind:value={edit.password}
						required={!edit.has_password}
						maxlength="1000"
						autocomplete="new-password"
						placeholder={edit.has_password ? '••••••••' : m.sources_password_placeholder()}
					/>
				</label>
			</div>
			<label>{m.sources_mailbox()} <input bind:value={edit.mailbox} required maxlength="200" /></label>
			<label
				>
				<Rich text={m.sources_senders()} />
				<textarea rows="3" bind:value={edit.senders} required placeholder={m.sources_senders_placeholder()}></textarea>
			</label>
			<div class="grid2">
				<label
					>{m.sources_after()}
					<select bind:value={edit.after}>
						<option value="move">{m.sources_after_move()}</option>
						<option value="mark_read">{m.sources_after_mark_read()}</option>
						<option value="delete">{m.sources_after_delete()}</option>
					</select>
				</label>
				{#if edit.after === 'move'}
					<label>{m.sources_move_to()} <input bind:value={edit.move_to} required maxlength="200" /></label>
				{/if}
			</div>
			<label
				>{m.sources_trusted_server()}
				<input
					bind:value={edit.trusted_authserv_id}
					maxlength="253"
					autocomplete="off"
					spellcheck="false"
					placeholder={m.sources_trusted_placeholder()}
				/>
			</label>
			<p class="muted small">
				<Rich text={m.sources_trusted_help()} />
			</p>
			<label class="inline">
				<input type="checkbox" bind:checked={edit.require_authenticated_sender} /> {m.sources_require_auth()}
			</label>
			<p class="muted small">
				{m.sources_require_auth_help()}
			</p>
			<label class="inline">
				<input type="checkbox" bind:checked={edit.keep_body} /> {m.sources_keep_body()}
			</label>
			<p class="muted small">
				{m.sources_unread_help()}
			</p>
		{/if}
		<label
			>{m.sources_tags()}
			<select multiple bind:value={edit.tag_ids} size="4">
				{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
			</select>
		</label>
		<label class="inline"><input type="checkbox" bind:checked={edit.enabled} /> {m.sources_active()}</label>
		<div class="row">
			<button>{m.common_save()}</button>
			<button type="button" class="secondary" onclick={() => (edit = null)}>{m.common_cancel()}</button>
		</div>
	</form>
{:else}
	<div class="row">
		<button onclick={() => open(undefined, 'folder')}>{m.sources_new_folder()}</button>
		<button class="secondary" onclick={() => open(undefined, 'imap')}>{m.sources_new_mailbox()}</button>
	</div>
{/if}

{#each sources as s (s.id)}
	<div class="card source" class:disabled={!s.enabled}>
		<div class="row head">
			<strong>{s.name}</strong>
			<span class="badge">{s.kind === 'folder' ? m.sources_badge_folder() : m.sources_badge_email()}</span>
			{#if !s.enabled}<span class="badge">{m.sources_inactive()}</span>{/if}
			<span class="muted">{summary(s)} · {every(s.interval_secs)}</span>
			<span class="spacer"></span>
			<button class="secondary small" disabled={!s.enabled || s.run_requested} onclick={() => runNow(s)}
				>{s.run_requested ? m.sources_run_pending() : m.sources_run_now()}</button
			>
			<button class="secondary small" onclick={() => open(s)}>{m.common_edit()}</button>
			<button class="danger small" onclick={() => remove(s)}>{m.common_delete()}</button>
		</div>
		{#if s.last_error}
			<p class="error small">{m.sources_last_failed({ date: s.last_run_at ? formatDate(s.last_run_at) : '?', error: s.last_error })}</p>
		{:else if s.last_ok_at}
			<p class="small">{m.sources_last_ok({ date: formatDate(s.last_ok_at), report: counts(s.last_report) })}</p>
		{:else}
			<p class="muted small">{m.sources_never_run()}</p>
		{/if}
		{#if s.last_report.events?.length}
			<details>
				<summary class="small">{m.sources_details({ n: s.last_report.events.length })}</summary>
				<ul class="small">
					{#each s.last_report.events as ev, i (i)}<li>{ev}</li>{/each}
				</ul>
			</details>
		{/if}
	</div>
{:else}
	{#if !edit}<p class="muted">{m.sources_empty()}</p>{/if}
{/each}

<style>
	.source.disabled {
		opacity: 0.7;
	}
	.head {
		align-items: center;
	}
	.spacer {
		flex: 1;
	}
	.small {
		font-size: 0.85rem;
	}
	.source p {
		margin: 0.4rem 0 0;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
</style>
