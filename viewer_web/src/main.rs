#[cfg(not(target_arch = "wasm32"))]
fn main() {
    println!("conveyor_viewer_web targets wasm32-unknown-unknown.");
    println!(
        "Run `trunk serve` inside `viewer_web/` for web, or `cargo run -p conveyor_viewer` for native desktop."
    );
}

#[cfg(target_arch = "wasm32")]
mod web {
    use conveyor_viewer_shared::{
        Lang, Viewer, configure_context_with_cjk_font,
        model::{DEFAULT_SCENE, SCENES},
    };
    use eframe::egui;
    use std::cell::Cell;
    use std::rc::Rc;
    use wasm_bindgen::JsCast;

    const CJK_FONT: &[u8] = include_bytes!("../assets/NotoSansSC-Subset.ttf");

    struct WebViewer {
        viewer: Viewer,
        shared_lang: Rc<Cell<Lang>>,
        last_lang: Lang,
    }

    impl eframe::App for WebViewer {
        fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            self.viewer.update(ctx);
            let current = self.viewer.lang();
            if current != self.last_lang {
                self.last_lang = current;
                self.shared_lang.set(current);
                apply_document_title(current);
            }
        }
    }

    fn apply_document_title(lang: Lang) {
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            doc.set_title(match lang {
                Lang::Zh => "conveyor-belt-engine · 方格世界",
                Lang::En => "conveyor-belt-engine · Live Demo",
            });
        }
    }

    fn initial_scene(window: &web_sys::Window) -> usize {
        let Ok(search) = window.location().search() else {
            return DEFAULT_SCENE;
        };
        for pair in search.trim_start_matches('?').split('&') {
            if let Some(value) = pair.strip_prefix("scene=")
                && let Ok(index) = value.parse::<usize>()
            {
                return index.min(SCENES.len() - 1);
            }
        }
        DEFAULT_SCENE
    }

    fn initial_lang(window: &web_sys::Window) -> Lang {
        if let Ok(search) = window.location().search() {
            for pair in search.trim_start_matches('?').split('&') {
                if let Some(value) = pair.strip_prefix("lang=")
                    && let Some(lang) = Lang::parse(value)
                {
                    return lang;
                }
            }
        }
        if let Some(browser_lang) = window.navigator().language()
            && Lang::parse(&browser_lang) == Some(Lang::Zh)
        {
            return Lang::Zh;
        }
        Lang::En
    }

    fn download_snapshot(lang: Lang, filename: &str, json: &str) -> Result<String, String> {
        let window = web_sys::window().ok_or_else(|| match lang {
            Lang::Zh => "无法访问浏览器窗口".to_string(),
            Lang::En => "Cannot access browser window".to_string(),
        })?;
        let document = window.document().ok_or_else(|| match lang {
            Lang::Zh => "无法访问页面文档".to_string(),
            Lang::En => "Cannot access page document".to_string(),
        })?;
        let parts = js_sys::Array::new();
        parts.push(&wasm_bindgen::JsValue::from_str(json));
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type("application/json;charset=utf-8");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &bag).map_err(
            |_| match lang {
                Lang::Zh => "创建快照 Blob 失败".to_string(),
                Lang::En => "Failed to create snapshot Blob".to_string(),
            },
        )?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| match lang {
            Lang::Zh => "创建下载链接失败".to_string(),
            Lang::En => "Failed to create download URL".to_string(),
        })?;
        let anchor: web_sys::HtmlAnchorElement = document
            .create_element("a")
            .map_err(|_| match lang {
                Lang::Zh => "创建下载元素失败".to_string(),
                Lang::En => "Failed to create download element".to_string(),
            })?
            .dyn_into()
            .map_err(|_| match lang {
                Lang::Zh => "下载元素类型转换失败".to_string(),
                Lang::En => "Failed to cast download element".to_string(),
            })?;
        anchor.set_href(&url);
        anchor.set_download(filename);
        anchor.click();
        let _ = web_sys::Url::revoke_object_url(&url);
        Ok(match lang {
            Lang::Zh => format!("{filename}（已触发浏览器下载）"),
            Lang::En => format!("{filename} (browser download triggered)"),
        })
    }

    pub fn run() {
        wasm_bindgen_futures::spawn_local(async {
            let Some(window) = web_sys::window() else {
                return;
            };
            let Some(document) = window.document() else {
                return;
            };
            let scene = initial_scene(&window);
            let lang = initial_lang(&window);
            apply_document_title(lang);
            let Some(canvas) = document
                .get_element_by_id("conveyor_canvas")
                .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            else {
                return;
            };
            let web_options = eframe::WebOptions::default();
            let start_result = eframe::WebRunner::new()
                .start(
                    canvas,
                    web_options,
                    Box::new(move |cc| {
                        configure_context_with_cjk_font(&cc.egui_ctx, Some(CJK_FONT.to_vec()));
                        let shared_lang = Rc::new(Cell::new(lang));
                        let exporter_lang = Rc::clone(&shared_lang);
                        let mut viewer = Viewer::new(scene);
                        viewer.set_lang(lang);
                        viewer.set_snapshot_exporter(move |filename, json| {
                            download_snapshot(exporter_lang.get(), filename, json)
                        });
                        Ok(Box::new(WebViewer {
                            viewer,
                            shared_lang,
                            last_lang: lang,
                        }))
                    }),
                )
                .await;

            if let Some(loading) = document.get_element_by_id("loading") {
                match start_result {
                    Ok(()) => loading.remove(),
                    Err(err) => {
                        if let Some(text) = document.get_element_by_id("loading_text") {
                            let msg = match lang {
                                Lang::Zh => format!("启动失败（需要浏览器支持 WebGL）：{err:?}"),
                                Lang::En => {
                                    format!("Failed to start (WebGL required): {err:?}")
                                }
                            };
                            text.set_text_content(Some(&msg));
                        }
                    }
                }
            }
        });
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    web::run();
}
