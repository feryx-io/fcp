from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.node_value_view import NodeValueView
  from ..models.source_view import SourceView





T = TypeVar("T", bound="EffectiveSettingView")



@_attrs_define
class EffectiveSettingView:
    """ One key's effective value.

        Attributes:
            key (str):
            secret (bool):
            set_ (bool): Whether any layer sets it (for a secret: whether it is set where it
                takes effect).
            value (Any | Unset): The value in effect; none for a secret, and for a key left at its
                default.
            reference (None | str | Unset): A secret's secret-manager reference, when it is given as one.
            source (None | SourceView | Unset):
            nodes (list[NodeValueView] | Unset): Nodes with values of their own (a node setting, for the kind).
     """

    key: str
    secret: bool
    set_: bool
    value: Any | Unset = UNSET
    reference: None | str | Unset = UNSET
    source: None | SourceView | Unset = UNSET
    nodes: list[NodeValueView] | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.node_value_view import NodeValueView # noqa: PLC0415
        from ..models.source_view import SourceView # noqa: PLC0415
        key = self.key

        secret = self.secret

        set_ = self.set_

        value = self.value

        reference: None | str | Unset
        if isinstance(self.reference, Unset):
            reference = UNSET
        else:
            reference = self.reference

        source: dict[str, Any] | None | Unset
        if isinstance(self.source, Unset):
            source = UNSET
        elif isinstance(self.source, SourceView):
            source = self.source.to_dict()
        else:
            source = self.source

        nodes: list[dict[str, Any]] | Unset = UNSET
        if not isinstance(self.nodes, Unset):
            nodes = []
            for nodes_item_data in self.nodes:
                nodes_item = nodes_item_data.to_dict()
                nodes.append(nodes_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "key": key,
            "secret": secret,
            "set": set_,
        })
        if value is not UNSET:
            field_dict["value"] = value
        if reference is not UNSET:
            field_dict["reference"] = reference
        if source is not UNSET:
            field_dict["source"] = source
        if nodes is not UNSET:
            field_dict["nodes"] = nodes

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.node_value_view import NodeValueView # noqa: PLC0415
        from ..models.source_view import SourceView # noqa: PLC0415
        d = dict(src_dict)
        key = d.pop("key")

        secret = d.pop("secret")

        set_ = d.pop("set")

        value = d.pop("value", UNSET)

        def _parse_reference(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reference = _parse_reference(d.pop("reference", UNSET))


        def _parse_source(data: object) -> None | SourceView | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                source_type_0 = SourceView.from_dict(data)



                return source_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SourceView | Unset, data)

        source = _parse_source(d.pop("source", UNSET))


        _nodes = d.pop("nodes", UNSET)
        nodes: list[NodeValueView] | Unset = UNSET
        if _nodes is not UNSET:
            nodes = []
            for nodes_item_data in _nodes:
                nodes_item = NodeValueView.from_dict(nodes_item_data)



                nodes.append(nodes_item)


        effective_setting_view = cls(
            key=key,
            secret=secret,
            set_=set_,
            value=value,
            reference=reference,
            source=source,
            nodes=nodes,
        )


        effective_setting_view.additional_properties = d
        return effective_setting_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
