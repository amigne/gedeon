<script lang="ts">
	// Sources automatiques (F-02, F-03) : dossiers surveillés et boîtes IMAP.
	import { api, errorMessage, formatDate } from './api';
	import { catalog } from './catalog.svelte';
	import { ask } from './dialog.svelte';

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

	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!edit) return;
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
		try {
			if (f.id) await api.put(`/sources/${f.id}`, body);
			else await api.post('/sources', body);
			edit = null;
			notice = 'Source enregistrée.';
			await load();
		} catch (err) {
			error = errorMessage(err);
		}
	}

	async function runNow(s: Source) {
		try {
			await api.post(`/sources/${s.id}/run`);
			notice = `Relève de « ${s.name} » demandée : elle a lieu dans les secondes qui suivent.`;
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	async function remove(s: Source) {
		const ok = await ask({
			title: 'Supprimer la source ?',
			message: `La source « ${s.name} » ne sera plus relevée. Les documents déjà importés sont conservés.`,
			confirmLabel: 'Supprimer',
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
		if (s.kind === 'folder') return `Dossier ${String(s.settings.path ?? '')}`;
		return `${String(s.settings.username ?? '')} @ ${String(s.settings.host ?? '')} · ${String(s.settings.mailbox ?? '')}`;
	}
	function every(secs: number): string {
		return secs < 120 ? `${secs} s` : secs < 7200 ? `${Math.round(secs / 60)} min` : `${Math.round(secs / 3600)} h`;
	}
	function counts(r: Source['last_report']): string {
		const parts = [
			r.imported ? `${r.imported} importé${r.imported > 1 ? 's' : ''}` : '',
			r.duplicates ? `${r.duplicates} doublon${r.duplicates > 1 ? 's' : ''}` : '',
			r.rejected ? `${r.rejected} refusé${r.rejected > 1 ? 's' : ''}` : '',
			r.ignored ? `${r.ignored} ignoré${r.ignored > 1 ? 's' : ''}` : ''
		].filter(Boolean);
		return parts.length ? parts.join(', ') : 'rien de nouveau';
	}
</script>

<p class="muted">
	Les sources déposent automatiquement les documents dans « À classer ». Un <strong>dossier surveillé</strong> est
	un sous-dossier de la racine prévue dans la configuration (<code>sources.watch_root</code>, <code>/inbox</code>
	dans Docker), alimenté par exemple par le FTP d’un scanner. Une <strong>boîte e-mail</strong> est relevée en
	IMAP chiffré (TLS) : seules les pièces jointes des expéditeurs autorisés sont importées.
</p>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if edit}
	<form class="card" onsubmit={save}>
		<h2>{edit.id ? 'Modifier la source' : edit.kind === 'folder' ? 'Nouveau dossier surveillé' : 'Nouvelle boîte e-mail'}</h2>
		<div class="grid2">
			<label>Nom <input bind:value={edit.name} required maxlength="100" placeholder="ex. Scanner du bureau" /></label>
			<label
				>Relève toutes les (minutes)
				<input type="number" min="0.5" max="1440" step="0.5" bind:value={edit.interval_min} required />
			</label>
		</div>
		{#if edit.kind === 'folder'}
			<label
				>Sous-dossier (relatif à la racine des dossiers surveillés)
				<input bind:value={edit.path} required maxlength="200" placeholder="ex. scanner" />
			</label>
			<p class="muted small">
				Un fichier est importé une fois complètement écrit, puis retiré du dossier. Les doublons vont dans
				<code>doublons/</code>, les fichiers refusés dans <code>erreurs/</code>, avec un fichier
				<code>.erreur.txt</code> expliquant pourquoi.
			</p>
		{:else}
			<div class="grid2">
				<label>Serveur IMAP <input bind:value={edit.host} required maxlength="253" placeholder="imap.exemple.ch" /></label>
				<label>Port (TLS) <input type="number" min="1" max="65535" bind:value={edit.port} required /></label>
			</div>
			<div class="grid2">
				<label>Identifiant <input bind:value={edit.username} required maxlength="200" autocomplete="off" /></label>
				<label
					>Mot de passe {edit.has_password ? '(laisser vide pour le conserver)' : ''}
					<input
						type="password"
						bind:value={edit.password}
						required={!edit.has_password}
						maxlength="1000"
						autocomplete="new-password"
						placeholder={edit.has_password ? '••••••••' : 'mot de passe d’application conseillé'}
					/>
				</label>
			</div>
			<label>Dossier relevé <input bind:value={edit.mailbox} required maxlength="200" /></label>
			<label
				>Expéditeurs autorisés (un par ligne : adresse complète ou <code>@domaine.ch</code>)
				<textarea rows="3" bind:value={edit.senders} required placeholder="scanner@exemple.ch&#10;@ma-banque.ch"></textarea>
			</label>
			<div class="grid2">
				<label
					>Après import
					<select bind:value={edit.after}>
						<option value="move">Déplacer le message</option>
						<option value="mark_read">Marquer comme lu</option>
						<option value="delete">Supprimer le message</option>
					</select>
				</label>
				{#if edit.after === 'move'}
					<label>Dossier de destination <input bind:value={edit.move_to} required maxlength="200" /></label>
				{/if}
			</div>
			<label
				>Serveur de confiance (facultatif)
				<input
					bind:value={edit.trusted_authserv_id}
					maxlength="253"
					autocomplete="off"
					spellcheck="false"
					placeholder="ex. mx.exemple.ch"
				/>
			</label>
			<p class="muted small">
				Identifiant écrit par votre serveur de messagerie au début de l’en-tête <code>Authentication-Results</code>,
				par ex. <code>mx.exemple.ch</code>. Recommandé : seul le verdict de ce serveur (SPF, DKIM, DMARC) est alors
				pris en compte. Vide : le premier en-tête du message fait foi.
			</p>
			<label class="inline">
				<input type="checkbox" bind:checked={edit.require_authenticated_sender} /> Exiger un expéditeur authentifié
				par le serveur de réception
			</label>
			<p class="muted small">
				Recommandé. Seuls les messages authentifiés pour le domaine de leur expéditeur (DMARC, ou SPF ou DKIM
				alignés) sont importés. Décochez si un expéditeur légitime est refusé comme « non authentifié » : seuls les
				échecs explicites sont alors refusés, et la liste des expéditeurs autorisés reste la seule protection contre
				une adresse falsifiée.
			</p>
			<label class="inline">
				<input type="checkbox" bind:checked={edit.keep_body} /> Conserver aussi le texte du message (fichier texte joint au document)
			</label>
			<p class="muted small">
				Seuls les messages non lus sont relevés. Ceux d’expéditeurs non autorisés sont marqués comme lus et
				signalés ci-dessous, jamais importés. Le mot de passe est chiffré et n’est jamais réaffiché.
			</p>
		{/if}
		<label
			>Étiquettes posées sur les documents reçus
			<select multiple bind:value={edit.tag_ids} size="4">
				{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
			</select>
		</label>
		<label class="inline"><input type="checkbox" bind:checked={edit.enabled} /> Active</label>
		<div class="row">
			<button>Enregistrer</button>
			<button type="button" class="secondary" onclick={() => (edit = null)}>Annuler</button>
		</div>
	</form>
{:else}
	<div class="row">
		<button onclick={() => open(undefined, 'folder')}>Nouveau dossier surveillé</button>
		<button class="secondary" onclick={() => open(undefined, 'imap')}>Nouvelle boîte e-mail</button>
	</div>
{/if}

{#each sources as s (s.id)}
	<div class="card source" class:disabled={!s.enabled}>
		<div class="row head">
			<strong>{s.name}</strong>
			<span class="badge">{s.kind === 'folder' ? 'Dossier' : 'E-mail'}</span>
			{#if !s.enabled}<span class="badge">inactive</span>{/if}
			<span class="muted">{summary(s)} · toutes les {every(s.interval_secs)}</span>
			<span class="spacer"></span>
			<button class="secondary small" disabled={!s.enabled || s.run_requested} onclick={() => runNow(s)}
				>{s.run_requested ? 'Relève demandée…' : 'Relever maintenant'}</button
			>
			<button class="secondary small" onclick={() => open(s)}>Modifier</button>
			<button class="danger small" onclick={() => remove(s)}>Supprimer</button>
		</div>
		{#if s.last_error}
			<p class="error small">Dernière relève en échec ({s.last_run_at ? formatDate(s.last_run_at) : "?"}) : {s.last_error}</p>
		{:else if s.last_ok_at}
			<p class="small">Dernière relève le {formatDate(s.last_ok_at)} : {counts(s.last_report)}.</p>
		{:else}
			<p class="muted small">Pas encore relevée.</p>
		{/if}
		{#if s.last_report.events?.length}
			<details>
				<summary class="small">Détail ({s.last_report.events.length})</summary>
				<ul class="small">
					{#each s.last_report.events as ev, i (i)}<li>{ev}</li>{/each}
				</ul>
			</details>
		{/if}
	</div>
{:else}
	{#if !edit}<p class="muted">Aucune source.</p>{/if}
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
