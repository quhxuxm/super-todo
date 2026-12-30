use dioxus::prelude::*;

use crate::components::icons::Icon;
use crate::i18n::tr;

static ALIPAY_QR: Asset = asset!("/assets/alipay-qr.jpg");

/// About panel with a short thank-you note and the developer's Alipay QR code.
#[component]
pub fn AboutModal() -> Element {
    rsx! {
        div { class: "settings-tab-content about-modal",
            div { class: "about-layout",
                div { class: "about-copy",
                    div { class: "about-heading",
                        span { class: "about-badge", Icon { name: "heart", size: 20 } }
                        div { class: "about-heading-copy",
                            h3 { class: "about-title",
                                {tr("感谢使用 Super Todo", "Thank you for using Super Todo")}
                            }
                            p { class: "about-tagline",
                                {tr(
                                    "一个由个人开发者用心打磨的小工具",
                                    "A small tool carefully crafted by a solo developer"
                                )}
                            }
                        }
                    }

                    p { class: "about-text",
                        {tr(
                            "Super Todo 是我利用业余时间独立开发、持续维护的作品。从想法、设计到每一行代码，再到一次次修复问题和打磨细节，背后都投入了大量时间与精力。",
                            "Super Todo is built and maintained independently in my spare time. From the first idea and design to every line of code, each bug fix and every small polish, it has taken a great deal of time and effort."
                        )}
                    }
                    p { class: "about-text",
                        {tr(
                            "开发并不容易，偶尔也会感到疲惫。但如果这个工具能让你的任务安排更清晰、生活更从容，那就是我继续做下去的动力。",
                            "Developing and maintaining it is not easy, and it can be exhausting at times. But if this tool helps you plan your tasks more clearly and go through your days more calmly, that is what keeps me going."
                        )}
                    }
                    p { class: "about-text",
                        {tr(
                            "如果它对你有一点点帮助，欢迎通过支付宝扫码给予一些支持。无论金额大小，都是莫大的鼓励。非常感谢你的理解、使用与支持！",
                            "If it has been even a little helpful to you, you are warmly welcome to scan the Alipay code to offer some support. Every contribution, big or small, is a huge encouragement. Thank you so much for your understanding, use and support!"
                        )}
                    }
                }

                div { class: "about-qr-card",
                    div { class: "about-qr-frame",
                        img {
                            class: "about-qr-image",
                            src: ALIPAY_QR,
                            alt: tr("支付宝收款码", "Alipay payment QR code"),
                            loading: "lazy",
                        }
                    }
                    div { class: "about-qr-title",
                        {tr("支付宝扫码支持开发者", "Scan with Alipay to support the developer")}
                    }
                    div { class: "about-qr-note",
                        {tr("感谢每一份心意与支持", "Every contribution is deeply appreciated")}
                    }
                }
            }
        }
    }
}
