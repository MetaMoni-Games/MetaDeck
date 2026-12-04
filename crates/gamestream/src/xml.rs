use std::fmt::Display;

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";
const ROOT_NAME: &str = "root";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    Leaf {
        name: String,
        value: String,
    },
    Group {
        name: String,
        children: Vec<XmlNode>,
    },
}

impl XmlNode {
    pub fn leaf(name: &str, value: impl Display) -> Self {
        Self::Leaf {
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    pub fn group(name: &str, children: Vec<XmlNode>) -> Self {
        Self::Group {
            name: name.to_string(),
            children,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Leaf { name, .. } | Self::Group { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlDocument {
    attributes: Vec<(String, String)>,
    children: Vec<XmlNode>,
}

impl XmlDocument {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(status_code: i32) -> Self {
        let mut document = Self::new();
        document.attribute("status_code", status_code);
        document
    }

    pub fn is_empty(&self) -> bool {
        self.attributes.is_empty() && self.children.is_empty()
    }

    pub fn attribute(&mut self, name: &str, value: impl Display) {
        let text: String = value.to_string();
        for (existing_name, existing_value) in &mut self.attributes {
            if existing_name == name {
                *existing_value = text;
                return;
            }
        }
        self.attributes.push((name.to_string(), text));
    }

    pub fn put(&mut self, name: &str, value: impl Display) {
        let text: String = value.to_string();
        for child in &mut self.children {
            if let XmlNode::Leaf {
                name: existing_name,
                value: existing_value,
            } = child
                && existing_name == name
            {
                *existing_value = text;
                return;
            }
        }
        self.children.push(XmlNode::Leaf {
            name: name.to_string(),
            value: text,
        });
    }

    pub fn push(&mut self, node: XmlNode) {
        self.children.push(node);
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        for child in &self.children {
            if let XmlNode::Leaf {
                name: existing_name,
                value,
            } = child
                && existing_name == name
            {
                return Some(value);
            }
        }
        None
    }

    pub fn status_code(&self) -> Option<&str> {
        for (name, value) in &self.attributes {
            if name == "status_code" {
                return Some(value);
            }
        }
        None
    }

    pub fn children(&self) -> &[XmlNode] {
        &self.children
    }

    pub fn render(&self) -> String {
        let mut output: String = String::from(DECLARATION);
        if self.is_empty() {
            return output;
        }
        output.push('<');
        output.push_str(ROOT_NAME);
        for (name, value) in &self.attributes {
            output.push(' ');
            output.push_str(name);
            output.push_str("=\"");
            push_escaped(&mut output, value);
            output.push('"');
        }
        if self.children.is_empty() {
            output.push_str("/>");
            return output;
        }
        output.push('>');
        for child in &self.children {
            render_node(&mut output, child);
        }
        output.push_str("</root>");
        output
    }
}

fn render_node(output: &mut String, node: &XmlNode) {
    match node {
        XmlNode::Leaf { name, value } => {
            if value.is_empty() {
                output.push('<');
                output.push_str(name);
                output.push_str("/>");
                return;
            }
            output.push('<');
            output.push_str(name);
            output.push('>');
            push_escaped(output, value);
            output.push_str("</");
            output.push_str(name);
            output.push('>');
        }
        XmlNode::Group { name, children } => {
            if children.is_empty() {
                output.push('<');
                output.push_str(name);
                output.push_str("/>");
                return;
            }
            output.push('<');
            output.push_str(name);
            output.push('>');
            for child in children {
                render_node(output, child);
            }
            output.push_str("</");
            output.push_str(node.name());
            output.push('>');
        }
    }
}

fn push_escaped(output: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if text.chars().all(|character| character == ' ') {
        output.push_str("&#32;");
        output.push_str(&text[1..]);
        return;
    }
    for character in text.chars() {
        match character {
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '&' => output.push_str("&amp;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            other => output.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_tree_renders_only_the_declaration() {
        assert_eq!(
            XmlDocument::new().render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
        );
    }

    #[test]
    fn attribute_only_root_is_self_closing() {
        assert_eq!(
            XmlDocument::status(404).render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"404\"/>"
        );
    }

    #[test]
    fn children_follow_insertion_order_and_attributes_lead() {
        let mut document = XmlDocument::new();
        document.put("paired", 1);
        document.put("plaincert", "ABCD");
        document.attribute("status_code", 200);
        assert_eq!(
            document.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">\
             <paired>1</paired><plaincert>ABCD</plaincert></root>"
        );
    }

    #[test]
    fn put_replaces_an_existing_value_in_place() {
        let mut document = XmlDocument::new();
        document.put("a", 1);
        document.put("b", 2);
        document.put("a", 3);
        assert_eq!(document.get("a"), Some("3"));
        assert_eq!(document.children().len(), 2);
    }

    #[test]
    fn special_characters_are_escaped_in_text_and_attributes() {
        let mut document = XmlDocument::status(400);
        document.attribute("status_message", "a<b>&\"c\"'d'");
        document.put("hostname", "x<y>&z");
        let rendered: String = document.render();
        assert!(rendered.contains("status_message=\"a&lt;b&gt;&amp;&quot;c&quot;&apos;d&apos;\""));
        assert!(rendered.contains("<hostname>x&lt;y&gt;&amp;z</hostname>"));
    }

    #[test]
    fn groups_nest_and_empty_values_self_close() {
        let mut document = XmlDocument::status(200);
        document.push(XmlNode::group(
            "App",
            vec![
                XmlNode::leaf("AppTitle", "Desktop"),
                XmlNode::leaf("ID", "1"),
            ],
        ));
        document.put("empty", "");
        assert_eq!(
            document.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">\
             <App><AppTitle>Desktop</AppTitle><ID>1</ID></App><empty/></root>"
        );
    }

    #[test]
    fn xml_parser_utils_hpp_space_only_text_keeps_the_first_space_as_an_entity() {
        let mut document = XmlDocument::status(200);
        document.put("name", "   ");
        document.put("single", " ");
        document.attribute("note", "  ");
        assert_eq!(
            document.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\" note=\"&#32; \">\
             <name>&#32;  </name><single>&#32;</single></root>"
        );
    }

    #[test]
    fn xml_parser_utils_hpp_text_with_other_characters_keeps_spaces_as_they_are() {
        let mut document = XmlDocument::status(200);
        document.put("name", " a  b ");
        assert!(document.render().contains("<name> a  b </name>"));
    }

    #[test]
    fn xml_parser_write_hpp_nested_empty_group_and_leaf_self_close_without_whitespace() {
        let mut document = XmlDocument::status(200);
        document.push(XmlNode::group("Apps", Vec::new()));
        document.push(XmlNode::group("App", vec![XmlNode::leaf("ID", "")]));
        assert_eq!(
            document.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">\
             <Apps/><App><ID/></App></root>"
        );
    }
}
