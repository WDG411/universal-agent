# 按照 Markdown 标题或固定窗口划分父块，再对父块递归生成向量子块。语义上下文保存在父块，召回粒度由子块控制。

from __future__ import annotations  # 引入 annotations，供下文使用。

from uuid import UUID, uuid4  # 使用贯穿 API、数据库和检查点的标准标识类型，并生成独立的随机标识。

from langchain_core.documents import Document  # 引入 Document，供下文使用。
from langchain_text_splitters import (  # 从 langchain_text_splitters 引入下面这组依赖。
    MarkdownHeaderTextSplitter,  # 补全当前多行表达式的组成项。
    RecursiveCharacterTextSplitter,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。

from ..exceptions import DocumentParseError  # 引入 DocumentParseError，供下文使用。
from ..chunk_models import KnowledgeParentChunk  # 引入 KnowledgeParentChunk，供下文使用。

MAX_PARENT_CHUNK_CHARS = 2200  # 设置MAX_PARENT_CHUNK_CHARS。
_SEPARATORS = ["\n\n", "\n", "。", "；", ";", "，", ",", " ", ""]  # 设置_SEPARATORS。


class ParentChildSplitter:  # 定义 ParentChildSplitter 的数据结构与行为。
    """Small-to-Big 父子文档切分器：父块入 PostgreSQL 保留完整上下文，子块入 Milvus 提升召回精度"""

    _HEADERS_TO_SPLIT_ON = [  # 设置_HEADERS_TO_SPLIT_ON。
        ("#", "h1"),  # 附加这行文字到当前模板或固定值。
        ("##", "h2"),  # 附加这行文字到当前模板或固定值。
        ("###", "h3"),  # 附加这行文字到当前模板或固定值。
        ("####", "h4"),  # 附加这行文字到当前模板或固定值。
    ]  # 结束当前集合。

    # 为父块和子块生成共享归属信息，并为子块的标题前缀留出限制内的窗口。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def split(  # 声明 split 入口，具体输入和返回值由签名约束。
        cls,  # 接收参数 cls，类型由签名约束。
        markdown: str,  # 接收参数 markdown，类型由签名约束。
        *,  # 后续参数只能按名称传入。
        user_id: int,  # 传入账户 ID。
        kb_id: UUID,  # 传入知识库 ID。
        doc_id: UUID,  # 传入文档 ID。
        chunk_strategy: str,  # 接收参数 chunk_strategy，类型由签名约束。
        child_chunk_size: int,  # 接收参数 child_chunk_size，类型由签名约束。
        child_chunk_overlap: int,  # 接收参数 child_chunk_overlap，类型由签名约束。
    ) -> tuple[list[KnowledgeParentChunk], list[Document]]:  # 使用list作为当前表达式的输入。
        """将 Markdown 切分为 `(父语义块 ORM 列表, 子向量块 Document 列表)`"""
        cleaned = markdown.strip()  # 清理边缘的字符，结果存入cleaned。
        if not cleaned:  # 仅当条件成立时执行：未满足cleaned。
            raise DocumentParseError("文档正文为空，无法切分")  # 抛出创建 DocumentParseError 实例，交由上层处理。

        if chunk_strategy == "recursive_character":  # 仅当条件成立时执行：chunk_strategy等于「recursive_character」。
            raw_parents = cls._split_recursive_parents(cleaned, child_chunk_size)  # _split_recursive_parents 的结果，结果存入raw_parents。
        else:  # 处理前述条件未命中的分支。
            raw_parents = cls._split_markdown_parents(cleaned)  # _split_markdown_parents 的结果，结果存入raw_parents。

        parents = [  # 设置parents。
            KnowledgeParentChunk(id=uuid4(), doc_id=doc_id, section_path=path, content=text)  # 为调用传入 id。
            for path, text in raw_parents  # 持续消费当前序列的元素。
        ]  # 结束参数声明，进入函数体。
        children = cls.split_children(  # split_children 的结果，结果存入children。
            parents, user_id=user_id, kb_id=kb_id, child_chunk_size=child_chunk_size,  # 提供知识库 ID。
            child_chunk_overlap=child_chunk_overlap,  # 为调用传入 child_chunk_overlap。
        )  # 结束 cls.split_children 的参数列表。
        return parents, children  # 返回有序元组。

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def split_children(  # 声明 split_children 入口，具体输入和返回值由签名约束。
        parents: list[KnowledgeParentChunk], *, user_id: int, kb_id: UUID,  # 传入知识库 ID。
        child_chunk_size: int, child_chunk_overlap: int,  # 接收参数 child_chunk_size，类型由签名约束。
    ) -> list[Document]:  # 使用list作为当前表达式的输入。
        # 初次入库与重建索引使用同一个子块切分算法。重建时父块 ID 继续有效。
        child_chunks: list[Document] = []  # 设置子块列表或数量并声明其类型。
        for parent in parents:  # 逐项处理parents中的 parent。
            section_path = parent.section_path  # 设置章节层级。
            header_prefix = f"{' > '.join(section_path)}\n" if section_path else ""  # 按当前条件为header_prefix选择对应值。
            # 保留至少一半容量给正文，完整章节路径保存在父块中。
            header_prefix = header_prefix[:child_chunk_size // 2].rstrip()  # rstrip 的结果，结果存入header_prefix。
            if header_prefix:  # 仅当条件成立时执行：header_prefix。
                header_prefix += "\n"  # 在原值基础上更新header_prefix。
            body_size = child_chunk_size - len(header_prefix)  # 设置body_size。
            child_splitter = RecursiveCharacterTextSplitter(  # 创建 RecursiveCharacterTextSplitter 实例，结果存入child_splitter。
                chunk_size=body_size,  # 提供分块长度。
                chunk_overlap=min(child_chunk_overlap, body_size // 2),  # 提供相邻块的重叠长度。
                separators=_SEPARATORS,  # 为调用传入 separators。
                keep_separator="end",  # 为调用传入 keep_separator。
            )  # 结束 RecursiveCharacterTextSplitter 的参数列表。
            sub_docs = child_splitter.create_documents(  # 组装 documents，结果存入sub_docs。
                [parent.content],  # 使用parent作为当前表达式的输入。
                metadatas=[  # 为调用传入 metadatas。
                    {  # 补充当前集合的这一项。
                        "user_id": int(user_id),  # 将账户 ID加入当前映射。
                        "kb_id": str(kb_id),  # 将知识库 ID加入当前映射。
                        "doc_id": str(parent.doc_id),  # 将文档 ID加入当前映射。
                        "parent_id": str(parent.id),  # 将父块 ID加入当前映射。
                    }  # 结束当前键值映射。
                ],  # 结束当前集合。
            )  # 结束 child_splitter.create_documents 的参数列表。
            for child in sub_docs:  # 逐项处理sub_docs中的 child。
                child.page_content = f"{header_prefix}{child.page_content}".strip()  # 清理边缘的字符，结果存入child.page_content。
                child_chunks.append(child)  # 把当前项追加到末尾。

        return child_chunks  # 返回子块列表或数量。

    # 以章节路径组织 Markdown 内容，过长章节进一步限制父块长度。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def _split_markdown_parents(cls, markdown: str) -> list[tuple[list[str], str]]:  # 声明 _split_markdown_parents 入口，具体输入和返回值由签名约束。
        md_splitter = MarkdownHeaderTextSplitter(  # 创建 MarkdownHeaderTextSplitter 实例，结果存入md_splitter。
            headers_to_split_on=cls._HEADERS_TO_SPLIT_ON,  # 为调用传入 headers_to_split_on。
            strip_headers=True,  # 为调用传入 strip_headers。
        )  # 结束 MarkdownHeaderTextSplitter 的参数列表。
        sections = md_splitter.split_text(markdown)  # split_text 的结果，结果存入sections。
        guard_splitter = RecursiveCharacterTextSplitter(  # 创建 RecursiveCharacterTextSplitter 实例，结果存入guard_splitter。
            chunk_size=MAX_PARENT_CHUNK_CHARS,  # 提供分块长度。
            chunk_overlap=120,  # 提供相邻块的重叠长度。
            separators=_SEPARATORS,  # 为调用传入 separators。
            keep_separator="end",  # 为调用传入 keep_separator。
        )  # 结束 RecursiveCharacterTextSplitter 的参数列表。

        results: list[tuple[list[str], str]] = []  # 设置results并声明其类型。
        for sec in sections:  # 逐项处理sections中的 sec。
            text = sec.page_content.strip()  # 清理边缘的字符，结果存入text。
            if not text:  # 仅当条件成立时执行：未满足text。
                continue  # 结束当前项的处理并检查下一项。
            section_path = [str(v) for v in sec.metadata.values() if str(v).strip()]  # 设置章节层级。
            if len(text) <= MAX_PARENT_CHUNK_CHARS:  # 仅当条件成立时执行：统计元素数量最多为MAX_PARENT_CHUNK_CHARS。
                results.append((section_path, text))  # 把当前项追加到末尾。
            else:  # 处理前述条件未命中的分支。
                for sub_text in guard_splitter.split_text(text):  # 逐项处理split_text 的结果中的 sub_text。
                    if sub_text.strip():  # 仅当条件成立时执行：清理边缘的字符。
                        results.append((section_path, sub_text.strip()))  # 把当前项追加到末尾。
        return results  # 返回results。

    # 无稳定标题层级的正文按字符和分隔符切分。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    # 声明 _split_recursive_parents 入口，具体输入和返回值由签名约束。
    def _split_recursive_parents(markdown: str, child_chunk_size: int) -> list[tuple[list[str], str]]:
        parent_size = min(max(child_chunk_size * 3, 1200), MAX_PARENT_CHUNK_CHARS)  # min 的结果，结果存入parent_size。
        splitter = RecursiveCharacterTextSplitter(  # 创建 RecursiveCharacterTextSplitter 实例，结果存入splitter。
            chunk_size=parent_size,  # 提供分块长度。
            chunk_overlap=120,  # 提供相邻块的重叠长度。
            separators=_SEPARATORS,  # 为调用传入 separators。
            keep_separator="end",  # 为调用传入 keep_separator。
        )  # 结束 RecursiveCharacterTextSplitter 的参数列表。
        return [([], piece.strip()) for piece in splitter.split_text(markdown) if piece.strip()]  # 返回逐项生成的列表。
