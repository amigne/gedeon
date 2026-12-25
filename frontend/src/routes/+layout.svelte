<script lang="ts">
	import '../app.css';
	import { beforeNavigate, goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, Dialog, dialog, listQuery, m, saved, session, type Version } from '#lib';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const publicPaths = ['/connexion'];
	let isPublic = $derived(publicPaths.includes(page.url.pathname));

	// Au démarrage : récupère la session, sinon redirige vers la connexion.
	$effect(() => {
		if (session.loaded) return;
		session.load().then((user) => {
			if (!user && !publicPaths.includes(page.url.pathname)) goto('/connexion');
		});
	});

	// Recherches enregistrées de l'utilisateur connecté (épinglées dans le menu).
	$effect(() => {
		if (session.user) saved.load(true).catch(() => {});
		else saved.reset();
	});
	// A dialog belongs to the page that opened it: leaving the page cancels it.
	beforeNavigate(() => dialog.close(null));

	let currentList = $derived(page.url.pathname === '/documents' ? listQuery(page.url.searchParams) : null);

	// Pied de page : version du serveur, lue une fois par chargement de l'application (et
	// jamais avant la connexion). En cas d'échec, le numéro manque, sans message d'erreur.
	const REPO = 'https://github.com/amigne/gedeon';
	let version = $state('');
	let versionAsked = false;
	$effect(() => {
		if (!session.user || versionAsked) return;
		versionAsked = true;
		api
			.get<Version>('/version')
			.then((v) => (version = v.version))
			.catch(() => {});
	});

	// Accès direct à une page protégée après déconnexion.
	$effect(() => {
		if (session.loaded && !session.user && !isPublic) goto('/connexion');
	});
</script>

<svelte:head>
	<link rel="icon" href="/favicon.svg" />
</svelte:head>

{#if isPublic}
	{@render children()}
{:else if session.user}
	<div class="page">
		<header>
			<nav>
				<a class="brand" href="/">Gedeon</a>
				<a href="/documents" class:active={page.url.pathname.startsWith('/documents')}>{m.common_documents()}</a>
				<a href="/dossiers" class:active={page.url.pathname.startsWith('/dossiers')}>{m.common_folders()}</a>
				{#each saved.pinned as s (s.id)}
					<a href="/documents?{s.query}" class="pinned" class:active={currentList === s.query} title={m.nav_saved_search()}
						>{s.name}</a
					>
				{/each}
				{#if session.user.role !== 'reader'}
					<a href="/parametres" class:active={page.url.pathname.startsWith('/parametres')}
						>{m.nav_settings()}</a
					>
				{/if}
				{#if session.user.role === 'admin'}
					<a href="/admin/utilisateurs" class:active={page.url.pathname.startsWith('/admin/utilisateurs')}
						>{m.nav_users()}</a
					>
					<a href="/admin/journal" class:active={page.url.pathname.startsWith('/admin/journal')}
						>{m.nav_audit()}</a
					>
				{/if}
			</nav>
			<div class="user">
				<a href="/compte" class:active={page.url.pathname === '/compte'}>{session.user.display_name}</a>
				<button class="secondary small" onclick={() => session.logout()}>{m.nav_logout()}</button>
			</div>
		</header>
		<main>
			{@render children()}
		</main>
		<footer class="muted small">
			<a href="{REPO}/blob/master/CHANGELOG.md" target="_blank" rel="noopener noreferrer" title={m.nav_changelog()}
				>Gedeon{version ? ` ${version}` : ''}</a
			>
			<a href={REPO} target="_blank" rel="noopener noreferrer">{m.nav_source_code()}</a>
			<a href="{REPO}/blob/master/LICENSE" target="_blank" rel="noopener noreferrer" title={m.nav_licence()}>AGPL-3.0</a>
		</footer>
	</div>
	<Dialog />
{:else}
	<p class="loading muted">{m.common_loading()}</p>
{/if}

<style>
	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: 1rem;
		flex-wrap: wrap;
		padding: 0.6rem 1.25rem;
		background: var(--surface);
		border-bottom: 1px solid var(--border);
	}

	nav,
	.user {
		display: flex;
		align-items: center;
		gap: 1rem;
	}

	nav a,
	.user a {
		color: var(--muted);
		text-decoration: none;
	}

	nav a.pinned::before {
		content: '⌕ ';
		opacity: 0.7;
	}
	nav a.active,
	.user a.active,
	nav a:hover,
	.user a:hover {
		color: var(--text);
	}

	.brand {
		font-weight: 700;
		color: var(--accent) !important;
		margin-right: 0.5rem;
	}

	/* Pied de page en bas de la fenêtre même si la page est courte, sans être fixe. */
	.page {
		display: flex;
		flex-direction: column;
		min-height: 100vh;
		min-height: 100dvh;
	}
	footer {
		display: flex;
		justify-content: center;
		flex-wrap: wrap;
		gap: 0.25rem 1.25rem;
		padding: 0.75rem 1rem;
	}
	footer a {
		color: inherit;
		text-decoration: none;
	}
	footer a:hover,
	footer a:focus-visible {
		color: var(--text);
		text-decoration: underline;
	}

	main {
		flex: 1;
		width: 100%;
		max-width: 80rem;
		margin: 1.5rem auto;
		padding: 0 1rem;
	}

	.loading {
		text-align: center;
		margin-top: 4rem;
	}
</style>
