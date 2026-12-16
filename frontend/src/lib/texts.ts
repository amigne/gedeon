// Textes de l'interface du classement (F-64), regroupés ici pour permettre d'autres
// langues plus tard (§9.4). Le reste de l'interface sera externalisé de même au fil
// de l'eau.

export const texts = {
	status: {
		unconfirmed: 'Non confirmé',
		auto: 'Auto-confirmé',
		sample: 'À contrôler',
		confirmed: 'Confirmé'
	},
	aiPending: 'En attente de l’IA',
	aiPendingHelp:
		'L’état du document sera calculé après la proposition de l’IA. Si le plafond mensuel est atteint, le document est repris dès qu’il se libère.',
	sources: {
		human: 'saisie',
		import: 'import',
		gedeon: 'Gedeon',
		ai: 'IA'
	} as Record<string, string>,
	methods: {
		rule: 'règle',
		qr: 'QR-facture',
		name: 'nom reconnu',
		date: 'date du texte',
		similar: 'documents semblables',
		habit: 'catégorie habituelle',
		arrival: 'source d’arrivée',
		migration: 'migration',
		confirm: 'validation',
		edit: 'saisie',
		high: 'niveau élevé',
		medium: 'niveau moyen',
		low: 'niveau faible'
	} as Record<string, string>,
	fields: {
		category: 'Catégorie',
		correspondent: 'Correspondant',
		date: 'Date',
		tag: 'Étiquette',
		custom: 'Champ'
	} as Record<string, string>,
	candidates: {
		none: 'aucune',
		retainedHint: 'Valeur retenue',
		chooseHint: 'Choisir cette valeur',
		createAndChoose: 'Créer et choisir',
		newCorrespondent: (name: string) => `« ${name} » (nouveau)`,
		proposedTags: 'Proposées :',
		addTagHint: 'Ajouter cette étiquette',
		blocking: 'À vérifier avant l’auto-confirmation :',
		history: (n: number) => `Historique des propositions (${n})`,
		historyEmpty: 'Aucune proposition remplacée.',
		historyHead: ['Champ', 'Valeur', 'Source', 'Confiance', 'Proposée', 'Remplacée']
	},
	actions: {
		validate: 'Valider',
		validateNext: 'Valider et suivant',
		returnToFile: 'Renvoyer à classer',
		save: 'Enregistrer',
		validateSelection: 'Valider la sélection'
	},
	list: {
		missingRequired: 'Champs obligatoires manquants',
		toCheck: (n: number) =>
			`${n} ${n > 1 ? 'documents tirés au sort attendent' : 'document tiré au sort attend'} votre contrôle.`,
		startCheck: 'Contrôler'
	}
};
