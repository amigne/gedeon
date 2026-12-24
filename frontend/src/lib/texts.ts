// Libellés de l'interface du classement (F-64) choisis d'après une valeur de l'API. Les
// textes eux-mêmes sont dans messages/*.json (issue #138).
import { m } from './i18n';

export const texts = {
	status: {
		unconfirmed: m.status_unconfirmed(),
		auto: m.status_auto(),
		sample: m.status_sample(),
		confirmed: m.status_confirmed()
	},
	aiPending: m.ai_pending(),
	aiPendingHelp: m.ai_pending_help(),
	sources: {
		human: m.source_human(),
		import: m.source_import(),
		gedeon: m.source_gedeon(),
		ai: m.source_ai()
	} as Record<string, string>,
	methods: {
		rule: m.method_rule(),
		qr: m.method_qr(),
		name: m.method_name(),
		date: m.method_date(),
		similar: m.method_similar(),
		habit: m.method_habit(),
		arrival: m.method_arrival(),
		migration: m.method_migration(),
		confirm: m.method_confirm(),
		edit: m.method_edit(),
		high: m.method_high(),
		medium: m.method_medium(),
		low: m.method_low()
	} as Record<string, string>,
	fields: {
		category: m.common_category(),
		correspondent: m.common_correspondent(),
		date: m.common_date(),
		tag: m.common_tag(),
		custom: m.common_custom_field()
	} as Record<string, string>,
	candidates: {
		none: m.candidates_none(),
		retainedHint: m.candidates_retained_hint(),
		chooseHint: m.candidates_choose_hint(),
		createAndChoose: m.candidates_create_and_choose(),
		newCorrespondent: (name: string) => m.candidates_new_correspondent({ name }),
		proposedTags: m.candidates_proposed_tags(),
		addTagHint: m.candidates_add_tag_hint(),
		blocking: m.candidates_blocking(),
		history: (n: number) => m.candidates_history({ n }),
		historyEmpty: m.candidates_history_empty(),
		historyHead: [
			m.common_custom_field(),
			m.candidates_value(),
			m.candidates_source(),
			m.candidates_confidence(),
			m.candidates_proposed(),
			m.candidates_replaced()
		]
	},
	actions: {
		validate: m.common_validate(),
		validateNext: m.action_validate_next(),
		returnToFile: m.action_return_to_file(),
		save: m.common_save(),
		validateSelection: m.action_validate_selection()
	},
	list: {
		missingRequired: m.list_missing_required(),
		toCheck: (n: number) => m.list_to_check({ n }),
		startCheck: m.list_start_check()
	}
};
