<script lang="ts">
	// Envoi d'e-mails : serveur SMTP et e-mail de test (administrateurs).
	import { api, errorMessage, formatDate } from './api';

	type TlsMode = 'implicit' | 'starttls';
	interface Settings {
		configured: boolean;
		host: string;
		port: number;
		tls: TlsMode;
		from_address: string;
		from_name: string;
		username: string;
		has_password: boolean;
		max_total_mb: number;
		updated_at: string | null;
	}

	let data = $state<Settings | null>(null);
	let form = $state({
		host: '',
		port: 465,
		tls: 'implicit' as TlsMode,
		from_address: '',
		from_name: '',
		username: '',
		password: '',
		max_total_mb: 15
	});
	let testTo = $state('');
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		form = {
			host: s.host,
			port: s.port,
			tls: s.tls,
			from_address: s.from_address,
			from_name: s.from_name,
			username: s.username,
			password: '',
			max_total_mb: s.max_total_mb
		};
	}

	$effect(() => {
		api
			.get<Settings>('/settings/smtp')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
	});

	// Le mot de passe enregistré n'est gardé que pour le même serveur et le même identifiant.
	let keepPassword = $derived(
		!!data?.has_password &&
			form.host.trim().toLowerCase() === data.host &&
			Number(form.port) === data.port &&
			form.username.trim() === data.username
	);

	// Port usuel du mode choisi, tant que l'administrateur n'en a pas saisi un autre.
	function setTls(mode: TlsMode) {
		if (form.port === 465 || form.port === 587) form.port = mode === 'implicit' ? 465 : 587;
		form.tls = mode;
	}

	async function save(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		notice = '';
		busy = true;
		try {
			const body: Record<string, unknown> = { ...form, port: Number(form.port), max_total_mb: Number(form.max_total_mb) };
			if (!form.password) delete body.password;
			fill(await api.put<Settings>('/settings/smtp', body));
			notice = 'Réglages enregistrés.';
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function test() {
		error = '';
		notice = '';
		busy = true;
		try {
			const r = await api.post<{ recipients: string[] }>('/settings/smtp/test', testTo.trim() ? { to: testTo.trim() } : {});
			notice = `E-mail de test envoyé à ${r.recipients.join(', ')}.`;
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data}
	<form class="card" onsubmit={save}>
		<h2>Serveur d’envoi (SMTP)</h2>
		<p class="muted small">
			Sert à l’envoi de documents par e-mail et aux alertes des administrateurs (sauvegarde en échec, source en
			défaut), envoyées à l’adresse e-mail de leur compte. La connexion est toujours chiffrée.
		</p>
		<div class="grid2">
			<label>Serveur <input bind:value={form.host} required maxlength="253" placeholder="smtp.exemple.ch" /></label>
			<label>Port <input type="number" min="1" max="65535" bind:value={form.port} required /></label>
		</div>
		<fieldset>
			<legend>Chiffrement</legend>
			<label class="inline"
				><input type="radio" name="tls" checked={form.tls === 'implicit'} onchange={() => setTls('implicit')} /> TLS dès
				la connexion (port 465)</label
			>
			<label class="inline"
				><input type="radio" name="tls" checked={form.tls === 'starttls'} onchange={() => setTls('starttls')} /> STARTTLS
				obligatoire (port 587)</label
			>
		</fieldset>
		<div class="grid2">
			<label
				>Adresse de l’expéditeur
				<input type="email" bind:value={form.from_address} required maxlength="254" placeholder="ged@exemple.ch" />
			</label>
			<label>Nom affiché <input bind:value={form.from_name} maxlength="100" placeholder="Gedeon" /></label>
		</div>
		<div class="grid2">
			<label
				>Identifiant (vide : sans authentification)
				<input bind:value={form.username} maxlength="200" autocomplete="off" />
			</label>
			<label
				>Mot de passe {keepPassword ? '(laisser vide pour le conserver)' : ''}
				<input
					type="password"
					bind:value={form.password}
					required={!!form.username && !keepPassword}
					disabled={!form.username}
					maxlength="1000"
					autocomplete="new-password"
					placeholder={keepPassword ? '••••••••' : 'mot de passe d’application conseillé'}
				/>
			</label>
		</div>
		<label
			>Taille maximale d’un envoi (Mo, pièces jointes avant encodage)
			<input type="number" min="1" max="50" bind:value={form.max_total_mb} required />
		</label>
		<p class="muted small">
			Les pièces jointes grossissent d’environ un tiers en transit : 15 Mo donnent un message d’environ 20 Mo, ce
			que la plupart des serveurs acceptent. Le mot de passe est chiffré et n’est jamais réaffiché.
			{#if data.updated_at}Dernière modification : {formatDate(data.updated_at)}.{/if}
		</p>
		<div class="row">
			<button disabled={busy}>Enregistrer</button>
		</div>
	</form>

	<div class="card">
		<h2>E-mail de test</h2>
		{#if !data.configured}
			<p class="muted">Enregistrez d’abord le serveur et l’adresse de l’expéditeur.</p>
		{:else}
			<div class="row">
				<input
					type="email"
					bind:value={testTo}
					maxlength="254"
					placeholder="Destinataire (vide : l’adresse de votre compte)"
					aria-label="Destinataire de l’e-mail de test"
				/>
				<button class="secondary" disabled={busy} onclick={test}>Envoyer un e-mail de test</button>
			</div>
		{/if}
	</div>
{/if}

<style>
	.small {
		font-size: 0.85rem;
	}
	fieldset {
		border: none;
		padding: 0;
		margin: 0 0 0.75rem;
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem 1.5rem;
	}
	legend {
		padding: 0;
		margin-bottom: 0.3rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.row input {
		flex: 1;
		min-width: 14rem;
	}
</style>
