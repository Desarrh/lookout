//! Lecture tolérante de `settings.json` : un champ illisible (valeur d'une version plus récente, fichier
//! retouché à la main) ne coûte que lui, jamais les autres. Un fichier abîmé est mis de côté et la
//! dernière copie lisible (`settings.json.bak`) reprend sa place.
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn voisin(p: &Path, suffixe: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffixe);
    PathBuf::from(s)
}

/// Garde de `v` tout ce que `T` sait lire, le reste comme dans `T::default()`.
fn sauver<T: Serialize + DeserializeOwned + Default>(v: Value) -> T {
    let Value::Object(lus) = v else { return T::default() };
    let mut bon = serde_json::to_value(T::default()).unwrap_or_default();
    for (k, v) in lus {
        inserer::<T>(&mut bon, &[], &k, v);
    }
    serde_json::from_value(bon).unwrap_or_default()
}

/// Objet ou liste au bout de `chemin` dans `racine`.
fn suivre<'a>(racine: &'a mut Value, chemin: &[String]) -> Option<&'a mut Value> {
    chemin.iter().try_fold(racine, |v, k| v.get_mut(k))
}

/// Pose `v` sous `chemin`/`k` si le tout reste lisible, sinon descend dedans et garde ce qui passe.
fn inserer<T: DeserializeOwned>(racine: &mut Value, chemin: &[String], k: &str, v: Value) {
    let Some(Value::Object(o)) = suivre(racine, chemin) else { return };
    let avant = o.insert(k.to_string(), v.clone());
    if serde_json::from_value::<T>(racine.clone()).is_ok() {
        return;
    }
    let mut plus_loin = chemin.to_vec();
    plus_loin.push(k.to_string());
    let poser = |racine: &mut Value, v: Option<Value>| {
        if let Some(Value::Object(o)) = suivre(racine, chemin) {
            match v {
                Some(v) => o.insert(k.to_string(), v),
                None => o.remove(k),
            };
        }
    };
    match v {
        Value::Object(m) if chemin.len() < 6 => {
            // on repart de la valeur d'office ; si elle n'est pas un objet, d'un objet vide
            poser(racine, avant.clone().filter(Value::is_object).or(Some(Value::Object(Default::default()))));
            if serde_json::from_value::<T>(racine.clone()).is_err() {
                poser(racine, avant);
                return;
            }
            for (kk, vv) in m {
                inserer::<T>(racine, &plus_loin, &kk, vv);
            }
        }
        Value::Array(l) => {
            let mut garde = Vec::new();
            for x in l {
                garde.push(x);
                poser(racine, Some(Value::Array(garde.clone())));
                if serde_json::from_value::<T>(racine.clone()).is_err() {
                    garde.pop();
                }
            }
            poser(racine, Some(Value::Array(garde)));
            if serde_json::from_value::<T>(racine.clone()).is_err() {
                poser(racine, avant);
            }
        }
        _ => poser(racine, avant),
    }
}

/// Lit les réglages. Ne réécrit jamais `p` ; tient à jour `.bak`, la dernière version entièrement lisible.
pub fn lire<T: Serialize + DeserializeOwned + Default>(p: &Path) -> T {
    let Ok(b) = std::fs::read(p) else { return T::default() };
    let bak = voisin(p, ".bak");
    if let Ok(t) = serde_json::from_slice(&b) {
        if std::fs::read(&bak).ok().as_deref() != Some(&b[..]) {
            let _ = socle::paths::write_atomic(&bak, &b);
        }
        return t;
    }
    // jamais perdu : le fichier tel qu'il était, avant que la fermeture ne le réécrive
    let _ = std::fs::write(voisin(p, ".illisible"), &b);
    match serde_json::from_slice::<Value>(&b) {
        Ok(v) if v.is_object() => sauver(v),
        // même plus du JSON : la dernière bonne copie
        _ => std::fs::read(&bak).ok().and_then(|b| serde_json::from_slice(&b).ok()).map(sauver).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{Col, Settings, View};

    fn dossier(nom: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lookout-reglages-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Réglages d'une version plus récente : vue et colonne inconnues, champ en plus. Seuls ceux-là sautent.
    #[test]
    fn valeur_inconnue_ne_perd_rien_d_autre() {
        let d = dossier("inconnu");
        let p = d.join("settings.json");
        let mut s = Settings { whitelist: vec!["a.exe".into(), "b.exe".into()], eco_regles: vec!["c.exe".into()], par_appli: true, ..Default::default() };
        s.game_peaks.insert("jeu.exe".into(), crate::qol::GamePeak { name: "Jeu".into(), peak: 5, ..Default::default() });
        let mut v = serde_json::to_value(&s).unwrap();
        v["view"] = "Galaxie".into();
        v["cols"] = serde_json::json!(["Cpu", "Magie", "Mem"]);
        v["alerte_ram"] = "beaucoup".into();
        v["invente_en_2030"] = serde_json::json!({"x": 1});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        let l: Settings = super::lire(&p);
        assert_eq!((l.view, l.cols.clone(), l.alerte_ram), (View::Procs, vec![Col::Cpu, Col::Mem], 90));
        assert_eq!((l.whitelist.len(), l.eco_regles.len(), l.par_appli, l.game_peaks["jeu.exe"].peak), (2, 1, true, 5));
        // le champ inconnu est rendu tel quel à l'enregistrement
        assert_eq!(serde_json::to_value(&l).unwrap()["invente_en_2030"]["x"], 1);
        assert!(d.join("settings.json.illisible").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Fichier coupé en plein milieu : la dernière copie lisible reprend.
    #[test]
    fn fichier_abime_reprend_la_copie() {
        let d = dossier("abime");
        let p = d.join("settings.json");
        let s = Settings { whitelist: vec!["a.exe".into()], ..Default::default() };
        let b = serde_json::to_vec(&s).unwrap();
        std::fs::write(&p, &b).unwrap();
        assert_eq!(super::lire::<Settings>(&p).whitelist.len(), 1);
        std::fs::write(&p, &b[..b.len() / 2]).unwrap();
        assert_eq!(super::lire::<Settings>(&p).whitelist.len(), 1);
        std::fs::write(&p, b"").unwrap();
        assert_eq!(super::lire::<Settings>(&p).whitelist.len(), 1);
        assert_eq!(super::lire::<Settings>(&d.join("absent.json")).whitelist.len(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
