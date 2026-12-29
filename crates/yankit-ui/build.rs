use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

fn main() {
    let icons: Vec<_> = std::fs::read_dir("icons/phosphor")
        .expect("icons/phosphor")
        .map(|e| e.expect("icons/phosphor").path())
        .filter(|p| p.extension().is_some_and(|x| x == "svg"))
        .collect();
    CxxQtBuilder::new_qml_module(QmlModule::new("dev.yankit").qml_files([
        QmlFile::from("qml/Main.qml"),
        QmlFile::from("qml/Theme.qml").singleton(true),
        QmlFile::from("qml/ThemeIcon.qml"),
        QmlFile::from("qml/KeyHints.qml"),
        QmlFile::from("qml/YankitPanel.qml"),
        QmlFile::from("qml/EntryRow.qml"),
        QmlFile::from("qml/EntryDrag.qml"),
        QmlFile::from("qml/RowMouse.qml"),
        QmlFile::from("qml/SaveDialog.qml"),
        QmlFile::from("qml/NoteLabel.qml"),
        QmlFile::from("qml/PreviewPane.qml"),
        QmlFile::from("qml/TemplateView.qml"),
        QmlFile::from("qml/CardShadow.qml"),
        QmlFile::from("qml/Chip.qml"),
        QmlFile::from("qml/TonalButton.qml"),
        QmlFile::from("qml/KindIcon.qml"),
        QmlFile::from("qml/LayerPopup.qml"),
        QmlFile::from("qml/PlainPopup.qml"),
        QmlFile::from("qml/ActionMenu.qml"),
        QmlFile::from("qml/ManagerWindow.qml"),
        QmlFile::from("qml/ManagerRow.qml"),
        QmlFile::from("qml/ConfirmDialog.qml"),
        QmlFile::from("qml/ChoiceRow.qml"),
        QmlFile::from("qml/PathField.qml"),
        QmlFile::from("qml/FilePicker.qml"),
        QmlFile::from("qml/SettingsPage.qml"),
        QmlFile::from("qml/LockDialog.qml"),
        QmlFile::from("qml/GroupDialog.qml"),
        QmlFile::from("qml/CompareView.qml"),
        QmlFile::from("qml/CompareSide.qml"),
        QmlFile::from("qml/SettingsCard.qml"),
        QmlFile::from("qml/SettingRow.qml"),
        QmlFile::from("qml/ShortcutField.qml"),
        QmlFile::from("qml/EncryptionField.qml"),
        QmlFile::from("qml/ScriptRow.qml"),
        QmlFile::from("qml/SectionHeader.qml"),
        QmlFile::from("qml/TagBar.qml"),
        QmlFile::from("qml/TagEditor.qml"),
        QmlFile::from("qml/ToggleSwitch.qml"),
        QmlFile::from("qml/SegmentedControl.qml"),
        QmlFile::from("qml/InputField.qml"),
        QmlFile::from("qml/NumberField.qml"),
        QmlFile::from("qml/SizeField.qml"),
    ]))
    .qrc_resources(icons)
    .qt_module("Quick")
    .files(["src/model.rs"])
    .qt_module("Network")
    .cpp_file("src/blur.cpp")
    .cpp_file("src/offline.cpp")
    .build();
}
