//! This crate's text in Brazilian Portuguese; see `natizap_ui::i18n`.

use natizap_ui::Catalog;

/// The translations of this crate's text.
pub const PT_BR: Catalog = &[
    ("Tasks", "Tarefas"),
    ("Add a task", "Nova tarefa"),
    ("Assign to (name)", "Responsável (nome)"),
    ("Add a checklist line", "Novo item da lista"),
    ("Low", "Baixa"),
    ("Normal", "Normal"),
    ("High", "Alta"),
    ("Open", "Abertas"),
    ("Doing", "Fazendo"),
    ("Done", "Concluídas"),
    ("Overdue", "Atrasadas"),
    ("All", "Todas"),
    ("Due {when}", "Vence {when}"),
    ("Set due time", "Definir vencimento"),
    ("No due time", "Sem vencimento"),
    ("Use this due time", "Usar este vencimento"),
    (
        "Enter adds the task. The reminder rings at the due time.",
        "Enter adiciona a tarefa. O lembrete toca no vencimento.",
    ),
    ("For {name}", "Para {name}"),
    ("Priority", "Prioridade"),
    ("Open chat", "Abrir conversa"),
    ("Remove", "Remover"),
    ("Checklist", "Lista"),
    ("Assign from name above", "Atribuir pelo nome acima"),
    ("No tasks here.", "Nenhuma tarefa aqui."),
    (
        "Add one above, or right-click a message and choose Add to Tasks.",
        "Adicione acima, ou clique com o botão direito numa mensagem e escolha Adicionar às tarefas.",
    ),
    (
        "{open} open · {overdue} overdue",
        "{open} abertas · {overdue} atrasadas",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}
