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
    ("New task", "Nova tarefa"),
    ("Add task", "Adicionar tarefa"),
    ("Cancel", "Cancelar"),
    (
        "Select a task to see its checklist and details",
        "Selecione uma tarefa para ver a lista e os detalhes",
    ),
    ("Notes saved", "Notas salvas"),
    ("Assignee saved", "Responsável salvo"),
    ("Due time saved", "Vencimento salvo"),
    ("Reminder saved", "Lembrete salvo"),
    ("Checklist saved", "Lista salva"),
    (
        "Stay on top of what matters",
        "Fique por dentro do que importa",
    ),
    ("Total", "Total"),
    ("Filter", "Filtrar"),
    ("More", "Mais"),
    ("Open details", "Abrir detalhes"),
    ("Task details", "Detalhes da tarefa"),
    ("Priority saved", "Prioridade salva"),
    ("New task title", "Título da nova tarefa"),
    ("Completed this week", "Concluídas esta semana"),
    ("Due today", "Vencem hoje"),
    ("Reminders", "Lembretes"),
    ("Today", "Hoje"),
    ("Tomorrow", "Amanhã"),
    ("Upcoming", "Próximas"),
    ("Completed", "Concluídas"),
    ("Sort", "Ordenar"),
    ("Due", "Vencimento"),
    ("Name", "Nome"),
    ("Created", "Criação"),
    (
        "Search contact, message or title",
        "Buscar contato, mensagem ou título",
    ),
    ("Contacts", "Contatos"),
    (
        "No contact matches. Type a name and press Assign.",
        "Nenhum contato corresponde. Digite um nome e pressione Atribuir.",
    ),
    ("Close", "Fechar"),
    ("{status} · created {when}", "{status} · criada {when}"),
    ("Priority: {level}", "Prioridade: {level}"),
    ("Due date and time", "Data e hora de vencimento"),
    ("Reminder", "Lembrete"),
    ("Reminder is off.", "O lembrete está desligado."),
    ("Rings {when}", "Toca {when}"),
    (
        "No reminder until a due time or a reminder time is set.",
        "Sem lembrete até definir um vencimento ou um horário de lembrete.",
    ),
    ("Off", "Desligado"),
    ("At due time", "No vencimento"),
    ("1 hour before", "1 hora antes"),
    ("1 day before", "1 dia antes"),
    ("Custom time", "Horário personalizado"),
    ("Use this time", "Usar este horário"),
    ("Assign to", "Atribuir a"),
    ("Assign", "Atribuir"),
    (
        "Pick a contact, or type any name and press Assign.",
        "Escolha um contato, ou digite qualquer nome e pressione Atribuir.",
    ),
    ("Notes", "Notas"),
    ("Save notes", "Salvar notas"),
    ("Linked chat", "Conversa vinculada"),
    (
        "From a message in this chat",
        "De uma mensagem nesta conversa",
    ),
    ("Mark complete", "Marcar como concluída"),
    ("Reopen", "Reabrir"),
    ("Delete", "Excluir"),
    (
        "Press New task, or right-click a message and choose Add to Tasks.",
        "Pressione Nova tarefa, ou clique com o botão direito numa mensagem e escolha Adicionar às tarefas.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_catalog_is_sound() {
        natizap_ui::i18n::check(super::PT_BR);
    }
}
